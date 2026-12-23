//! MG-RAVENS JSON → [`DistNetwork`].
//!
//! The reader walks the document's class-hierarchy nesting into a flat
//! object index (so it does not depend on the exact abstract-class levels a
//! producer chose), then maps the distribution profile's concrete classes.
//! Objects with no typed mapping are preserved as [`UntypedObject`]s carrying
//! their raw JSON and root path, so a RAVENS → RAVENS conversion re-emits
//! them in place and every other target warns about them by name.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use crate::diagnostics::codes as C;
use crate::dss::geometry::companion::{Companion, Segment};
use crate::model::{
    ConductorMatrix, Configuration, DistBus, DistGenerator, DistIbr, DistLine, DistLineCode,
    DistLoad, DistLoadVoltageModel, DistShunt, DistSourceFormat, DistSwitch, DistTransformer,
    DistWinding, DistWindingConn, Extras, IbrPrimeMover, IbrTopology, MulticonductorNetwork,
    MulticonductorNetworkTables, UntypedObject, VoltageSource,
};
use crate::{Error, Result};

use super::{MAX_MATRIX_DIM, MRID_KEY, NORMAL_OPEN_KEY, natural_key, phase_terminal};

const FMT: &str = "MG-RAVENS";

/// Parse an in-memory MG-RAVENS JSON document into a
/// [`MulticonductorNetwork`], recording the reader's findings in `diags`.
///
/// # Errors
/// [`Error::Json`] on malformed JSON, a non-object top level, or a balanced
/// transmission-profile document (which belongs to the `powerio-tx` reader).
pub(crate) fn parse_ravens_collecting(
    text: &str,
    diags: &mut crate::collect::Diagnostics,
    companion: Option<&Companion>,
) -> Result<MulticonductorNetwork> {
    let root_value: Value = serde_json::from_str(text).map_err(|e| Error::Json {
        format: FMT,
        message: e.to_string(),
    })?;
    validate_shapes(&root_value)?;
    let Value::Object(root) = root_value else {
        return Err(Error::Json {
            format: FMT,
            message: "top level is not an object".into(),
        });
    };

    let doc = Doc::collect(&root);
    reject_balanced(&doc)?;

    let mut mapper = Mapper {
        doc: &doc,
        companion,
        net: MulticonductorNetwork::from_tables(MulticonductorNetworkTables {
            source_format: Some(DistSourceFormat::RavensJson),
            base_frequency: crate::dss::defaults::BASE_FREQUENCY,
            ..MulticonductorNetworkTables::default()
        }),
        diagnostics: crate::diagnostics::Diagnostics::new(),
        node_terminals: BTreeMap::new(),
        node_grounded: BTreeSet::new(),
        node_grounds: BTreeMap::new(),
        consumed: BTreeSet::new(),
        mapped_taps: BTreeSet::new(),
        ungrounded_single_phase: Vec::new(),
    };
    mapper.warn(
        &C::READ_RAVENS_DIST_VALUE_DEFAULTED,
        "MG-RAVENS carries no system frequency; base_frequency assumes the OpenDSS default \
         (60 Hz)",
    );
    mapper.run()?;

    let net = mapper.net;
    diags.absorb(mapper.diagnostics);
    crate::model::warn_unresolved_references(&net, diags);
    Ok(net)
}

// ---------------------------------------------------------------------------
// Document walk
// ---------------------------------------------------------------------------

fn validate_phase_code(field: &str, value: &Value) -> Result<()> {
    let malformed = |message| Error::Json {
        format: FMT,
        message,
    };
    let code = value
        .as_str()
        .ok_or_else(|| malformed(format!("{field} is not a phase code")))?;
    let suffix = kind_suffix(code);
    // At most four physical terminals, with two characters per split-phase
    // token. Bound before expanding strings, including malformed repeats.
    if suffix.len() > 8 {
        return Err(malformed(format!("{field}: phase code is too long")));
    }
    // The native schema also permits unspecified phases X/Y and writes the
    // pair of split phases as s12; retain the older s1s2 spelling below.
    if matches!(suffix, "none" | "X" | "XY" | "XN" | "XYN" | "s12" | "s12N") {
        return Ok(());
    }
    let phases = super::expand_phase_code(code);
    let mut seen = BTreeSet::new();
    if phases.concat() != suffix
        || phases
            .iter()
            .any(|p| phase_terminal(p).is_none_or(|terminal| !seen.insert(terminal)))
    {
        return Err(malformed(format!(
            "{field}: invalid or repeated phase in `{code}`"
        )));
    }
    Ok(())
}

fn validate_shapes(value: &Value) -> Result<()> {
    let malformed = |message| Error::Json {
        format: FMT,
        message,
    };
    match value {
        Value::Object(object) => {
            if object.get("Ravens.cimObjectType").and_then(Value::as_str)
                == Some("PerLengthPhaseImpedance")
            {
                let index = |value: &Value, field: &str| -> Result<usize> {
                    let number = value
                        .as_f64()
                        .filter(|n| {
                            n.is_finite()
                                && *n >= 1.0
                                && *n <= MAX_MATRIX_DIM as f64
                                && n.fract() == 0.0
                        })
                        .ok_or_else(|| {
                            malformed(format!(
                                "{field}: expected an integer in 1..={MAX_MATRIX_DIM}"
                            ))
                        })?;
                    Ok(number as usize)
                };
                let count = object
                    .get("PerLengthPhaseImpedance.conductorCount")
                    .map(|v| index(v, "PerLengthPhaseImpedance.conductorCount"))
                    .transpose()?;
                if let Some(value) = object.get("PerLengthPhaseImpedance.PhaseImpedanceData") {
                    let rows = value.as_array().ok_or_else(|| {
                        malformed(
                            "PerLengthPhaseImpedance.PhaseImpedanceData is not an array".into(),
                        )
                    })?;
                    for row in rows {
                        for field in ["PhaseImpedanceData.row", "PhaseImpedanceData.column"] {
                            let coordinate = row.get(field).ok_or_else(|| {
                                malformed(format!("impedance row has no {field}"))
                            })?;
                            let coordinate = index(coordinate, field)?;
                            if count.is_some_and(|n| coordinate > n) {
                                return Err(malformed(format!("{field} exceeds conductorCount")));
                            }
                        }
                    }
                }
            }
            for (field, child) in object {
                if matches!(
                    field.as_str(),
                    "Terminal.phases"
                        | "TransformerTankEnd.phases"
                        | "TransformerTankEnd.orderedPhases"
                ) {
                    validate_phase_code(field, child)?;
                }
                if matches!(
                    field.as_str(),
                    "ACLineSegment.ACLineSegmentPhase"
                        | "EnergyConsumer.EnergyConsumerPhase"
                        | "Switch.SwitchPhase"
                        | "TransformerTank.TransformerTankEnd"
                        | "TransformerTankInfo.TransformerEndInfos"
                ) && child
                    .as_array()
                    .is_some_and(|items| items.len() > MAX_MATRIX_DIM)
                {
                    return Err(malformed(format!(
                        "{field} has more than {MAX_MATRIX_DIM} entries"
                    )));
                }
                validate_shapes(child)?;
            }
        }
        Value::Array(items) => {
            for item in items {
                validate_shapes(item)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Every recorded object: its concrete `Ravens.cimObjectType`, the hash key
/// it is filed under (the pointer-resolution name), the root-relative hash
/// key path it was found at, whether it sits inline inside another object,
/// and its properties.
struct Obj {
    kind: String,
    name: String,
    /// Hash keys from the document root down to (excluding) the object's own
    /// key; array hops contribute nothing. Empty for inline objects.
    path: Vec<String>,
    /// True when the object is nested inside another collected object (an
    /// inline `Terminals` array entry, a transformer tank, …): it rides with
    /// its parent and is never preserved on its own.
    nested: bool,
    props: Map<String, Value>,
}

/// Check the native representation of every unresolved line before returning a
/// canonical document. Each line and the records it references must exist in the output.
pub(super) fn check_restored_lines(
    net: &MulticonductorNetwork,
    root: &Value,
) -> std::result::Result<(), powerio_core::Error> {
    let lines = net.untyped_objects().iter().filter(|u| {
        u.class == "ACLineSegment"
            && u.props
                .iter()
                .any(|(k, _)| k.as_deref() == Some(crate::readiness::UNRESOLVED_RAVENS_KEY))
    });
    let mut lines = lines.peekable();
    if lines.peek().is_none() {
        return Ok(());
    }
    let doc = Doc::collect(root.as_object().expect("the emitted root is an object"));
    let mut seen = BTreeSet::new();
    for u in lines {
        let fail = |why: &str| {
            powerio_core::Error::new(
                &C::BUILD_DIST_ELECTRICAL_INCOMPLETE,
                format!("ACLineSegment {}: {why}", u.name),
            )
        };
        let native = u
            .props
            .iter()
            .find(|(k, _)| k.as_deref() == Some("ravens_json"))
            .and_then(|(_, v)| serde_json::from_str::<Value>(v).ok())
            .ok_or_else(|| fail("missing native line data"))?;
        let actual = root
            .get("PowerSystemResource")
            .and_then(|v| v.pointer("/Equipment/ConductingEquipment/Conductor/ACLineSegment"))
            .and_then(|v| v.get(&u.name));
        if actual != Some(&native)
            || native.get("Ravens.cimObjectType").and_then(Value::as_str) != Some("ACLineSegment")
        {
            return Err(fail(
                "the native line could not be restored to its equipment table",
            ));
        }
        let mut todo = vec![&native];
        while let Some(value) = todo.pop() {
            match value {
                Value::Object(map) => todo.extend(map.values()),
                Value::Array(items) => todo.extend(items),
                Value::String(reference) if pointer_parts(value).is_some() => {
                    let target = doc
                        .resolve(value)
                        .ok_or_else(|| fail(&format!("missing native dependency {reference}")))?;
                    if seen.insert((&target.kind, &target.name)) {
                        todo.extend(target.props.values());
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// Name-keyed object index, walked out of the class-hierarchy nesting.
struct Doc {
    objects: Vec<Obj>,
    by_name: BTreeMap<String, Vec<usize>>,
}

impl Doc {
    fn collect(root: &Map<String, Value>) -> Doc {
        let mut objects = Vec::new();
        let mut path = Vec::new();
        for (key, value) in root {
            walk(Some(key), value, &mut path, false, &mut objects);
        }
        let mut by_name = BTreeMap::<_, Vec<_>>::new();
        for (index, obj) in objects.iter().enumerate() {
            by_name.entry(obj.name.clone()).or_default().push(index);
        }
        Doc { objects, by_name }
    }

    fn of_kind<'s>(&'s self, kind: &str) -> impl Iterator<Item = &'s Obj> {
        // Own the kind so the returned iterator's lifetime is tied to the
        // document, not to the caller's `kind` borrow.
        let kind = kind.to_owned();
        self.objects.iter().filter(move |o| o.kind == kind)
    }

    /// Objects of one concrete kind in natural name order. Hash tables carry
    /// no order, and lexicographic order puts `line10` before `line2`; the
    /// upstream numbering conventions make natural order the source order.
    fn sorted_of_kind(&self, kind: &str) -> Vec<&Obj> {
        let mut objects: Vec<&Obj> = self.of_kind(kind).collect();
        objects.sort_by_key(|o| natural_key(&o.name));
        objects
    }

    /// Resolve a `Class::'name'` pointer. RAVENS pointers name the target's
    /// hash key; the class in the pointer may be an ancestor of the object's
    /// concrete type when the target lives under that class in the document.
    fn resolve(&self, pointer: &Value) -> Option<&Obj> {
        let (class, name) = pointer_parts(pointer)?;
        let mut candidates = self.by_name.get(name)?.iter().map(|&i| &self.objects[i]);
        candidates.clone().find(|o| o.kind == class).or_else(|| {
            candidates.find(|o| !o.nested && o.path.iter().any(|ancestor| ancestor == class))
        })
    }
}

fn walk(
    name: Option<&str>,
    value: &Value,
    path: &mut Vec<String>,
    nested: bool,
    out: &mut Vec<Obj>,
) {
    match value {
        Value::Object(map) => {
            let is_object = map.get("Ravens.cimObjectType").and_then(Value::as_str);
            if let Some(kind) = is_object {
                let fallback = map
                    .get("IdentifiedObject.name")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                out.push(Obj {
                    kind: kind.to_owned(),
                    name: name.unwrap_or(fallback).to_owned(),
                    path: path.clone(),
                    nested,
                    props: map.clone(),
                });
            }
            let child_nested = nested || is_object.is_some();
            for (key, child) in map {
                path.push(name.unwrap_or_default().to_owned());
                walk(Some(key), child, path, child_nested, out);
                path.pop();
            }
        }
        Value::Array(items) => {
            for item in items {
                // Array hops keep the current path; entries are inline.
                if let Some(name) = name {
                    path.push(name.to_owned());
                    walk(None, item, path, nested, out);
                    path.pop();
                } else {
                    walk(None, item, path, nested, out);
                }
            }
        }
        _ => {}
    }
}

fn pointer_parts(pointer: &Value) -> Option<(&str, &str)> {
    let text = pointer.as_str()?;
    let (class, rest) = text.split_once("::'")?;
    Some((class, rest.strip_suffix('\'')?))
}

fn pointer_name(pointer: &Value) -> Option<&str> {
    pointer_parts(pointer).map(|(_, name)| name)
}

fn fnum(obj: &Obj, key: &str) -> Option<f64> {
    obj.props.get(key).and_then(Value::as_f64)
}

fn f_or(obj: &Obj, key: &str, default: f64) -> f64 {
    fnum(obj, key).unwrap_or(default)
}

fn fbool(obj: &Obj, key: &str) -> Option<bool> {
    obj.props.get(key).and_then(Value::as_bool)
}

fn fstr<'a>(obj: &'a Obj, key: &str) -> Option<&'a str> {
    obj.props.get(key).and_then(Value::as_str)
}

fn mrid(obj: &Obj) -> Option<String> {
    fstr(obj, "IdentifiedObject.mRID").map(str::to_owned)
}

fn kind_suffix(value: &str) -> &str {
    value.rsplit('.').next().unwrap_or(value)
}

/// One equipment terminal: sequence number, connectivity node, phase
/// letters, and the current-limit set it points at.
struct TerminalEntry {
    node: String,
    phases: Vec<String>,
    limit_set: Option<String>,
}

/// The inline `ConductingEquipment.Terminals` of an equipment (or a
/// transformer end), in sequence-number order.
fn terminal_entries(props: &Map<String, Value>) -> Vec<TerminalEntry> {
    let Some(Value::Array(items)) = props.get("ConductingEquipment.Terminals") else {
        return Vec::new();
    };
    let mut with_seq: Vec<(u64, TerminalEntry)> = items
        .iter()
        .filter_map(|t| {
            let t = t.as_object()?;
            let seq = t
                .get("ACDCTerminal.sequenceNumber")
                .and_then(Value::as_u64)
                .unwrap_or(1);
            let node = t
                .get("Terminal.ConnectivityNode")
                .and_then(pointer_name)?
                .to_owned();
            let phases = t
                .get("Terminal.phases")
                .and_then(Value::as_str)
                .map(super::expand_phase_code)
                .unwrap_or_default();
            let limit_set = t
                .get("ACDCTerminal.OperationalLimitSet")
                .and_then(pointer_name)
                .map(str::to_owned);
            Some((
                seq,
                TerminalEntry {
                    node,
                    phases,
                    limit_set,
                },
            ))
        })
        .collect();
    with_seq.sort_by_key(|(seq, _)| *seq);
    with_seq.into_iter().map(|(_, t)| t).collect()
}

fn wire_positions(spacing: &Obj) -> Vec<crate::cim::wire_info::Position> {
    use crate::cim::wire_info::Position;
    let number = |v: &Value| v.as_f64().or_else(|| v.as_str()?.trim().parse().ok());
    spacing
        .props
        .get("WireSpacingInfo.WirePositions")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .filter_map(Value::as_object)
        .map(|p| Position {
            sequence: p.get("WirePosition.sequenceNumber").and_then(number),
            x: p.get("WirePosition.xCoord").and_then(number),
            y: p.get("WirePosition.yCoord").and_then(number),
        })
        .collect()
}

/// Identity and connected phases used to match a line to an OpenDSS feeder.
fn companion_segment<'a>(
    doc: &'a Doc,
    obj: &'a Obj,
    spacing: &'a str,
    phases: &[(u64, String, &Map<String, Value>)],
    from: &'a TerminalEntry,
    to: &'a TerminalEntry,
) -> std::result::Result<Segment<'a>, String> {
    let segment_phases = phases
        .iter()
        .map(|(seq, letter, p)| {
            let node = phase_terminal(letter)
                .and_then(|s| s.parse::<i32>().ok())
                .ok_or_else(|| format!("unknown line phase {letter}"))?;
            if letter == "N" || !from.phases.contains(letter) || !to.phases.contains(letter) {
                return Err(
                    "OpenDSS companion requires matching phase terminals at both ends".to_owned(),
                );
            }
            let wire_name = p
                .get("PowerSystemResource.AssetDatasheet")
                .and_then(|v| doc.resolve(v))
                .and_then(|info| info.props.get("WireInfo.sizeDescription"))
                .and_then(Value::as_str);
            Ok((*seq, node, wire_name))
        })
        .collect::<std::result::Result<Vec<_>, String>>()?;
    if from.phases.len() != segment_phases.len() || to.phases.len() != segment_phases.len() {
        return Err("OpenDSS companion requires matching phase terminals at both ends".to_owned());
    }
    Ok(Segment {
        name: &obj.name,
        spacing,
        ends: [&from.node, &to.node],
        length_m: fnum(obj, "Conductor.length").ok_or("RAVENS line has no length to match")?,
        phases: segment_phases,
    })
}

/// Phase letters → terminal names, dropping codes the crate has no terminal
/// for. Neutral (`N`) maps to terminal 4 like everywhere else in the crate.
fn letters_to_terminals(letters: &[String]) -> Vec<String> {
    letters
        .iter()
        .filter_map(|l| phase_terminal(l))
        .map(str::to_owned)
        .collect()
}

fn shunt_matrix(
    obj: &Obj,
    map: &[String],
    axis: &str,
    positive: f64,
    sections: f64,
    delta: bool,
) -> Option<ConductorMatrix> {
    let n = map.len();
    let mut matrix = vec![vec![0.0; n]; n];
    if let Some(rows) = obj
        .props
        .get("ShuntCompensator.ShuntCompensatorPhase")
        .and_then(Value::as_array)
        .filter(|rows| !rows.is_empty())
    {
        for row in rows {
            let label = kind_suffix(row.get("ShuntCompensatorPhase.phase")?.as_str()?);
            let terminal = phase_terminal(label)?;
            let value = row
                .get(format!("LinearShuntCompensatorPhase.{axis}PerSection"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
                * row
                    .get("ShuntCompensatorPhase.sections")
                    .and_then(Value::as_f64)
                    .unwrap_or(sections);
            let pair = if delta && n == 2 {
                Some((0, 1))
            } else if delta {
                let other = match terminal {
                    "1" => "2",
                    "2" => "3",
                    "3" => "1",
                    _ => return None,
                };
                Some((
                    map.iter().position(|t| t == terminal)?,
                    map.iter().position(|t| t == other)?,
                ))
            } else {
                None
            };
            if let Some((i, j)) = pair {
                matrix[i][i] += value;
                matrix[j][j] += value;
                matrix[i][j] -= value;
                matrix[j][i] -= value;
            } else {
                let i = map.iter().position(|t| t == terminal)?;
                matrix[i][i] += value;
                if let Some(j) = map.iter().position(|t| crate::cim::is_wire_neutral(t))
                    && i != j
                    && rows.len() < n
                {
                    matrix[j][j] += value;
                    matrix[i][j] -= value;
                    matrix[j][i] -= value;
                }
            }
        }
    } else {
        let stated_zero = fnum(obj, &format!("LinearShuntCompensator.{axis}0PerSection"));
        let zero = stated_zero.map_or(positive, |v| v * sections);
        let hot_only = map.iter().all(|t| !crate::cim::is_wire_neutral(t));
        if delta && n == 2 && hot_only && (stated_zero.is_none() || zero == 0.0) {
            // MG-RAVENS supplies the branch admittance for one line-to-line capacitor.
            return Some(vec![vec![positive, -positive], vec![-positive, positive]]);
        }
        if n == 3 && positive.total_cmp(&zero).is_ne() && hot_only {
            return Some(crate::sequence::calc_phase_from_sequence(
                n,
                positive,
                zero,
                crate::sequence::SequenceThird::DivideFirst,
            ));
        }
        for (i, row) in matrix.iter_mut().enumerate() {
            row[i] = positive;
        }
    }
    Some(matrix)
}

fn energy_connection(obj: &Obj, hot: Vec<String>) -> Option<(Configuration, Vec<String>, usize)> {
    let connection = obj
        .props
        .get("EnergyConnection.PhaseConnectionDetail")
        .and_then(|detail| detail.get("PhaseConnectionDetail.phaseConnection"))
        .and_then(Value::as_str)
        .map(kind_suffix);
    let delta = match connection {
        Some("D") => true,
        None | Some("Y" | "Yn" | "I") => false,
        _ => return None,
    };
    let mut map = hot;
    if delta
        && let Some(rows) = obj
            .props
            .get("SynchronousMachine.SynchronousMachinePhase")
            .and_then(Value::as_array)
            .filter(|rows| rows.len() == 2)
    {
        let labels = rows
            .iter()
            .map(|r| {
                r.get("SynchronousMachinePhase.phase")?
                    .as_str()
                    .map(kind_suffix)
            })
            .collect::<Option<Vec<_>>>()?;
        for order in [
            ["1", "2", "3"],
            ["1", "3", "2"],
            ["2", "1", "3"],
            ["2", "3", "1"],
            ["3", "1", "2"],
            ["3", "2", "1"],
        ] {
            let proposed = order.map(str::to_string).to_vec();
            if super::channel_labels(Configuration::Delta, &proposed, 2).as_deref()
                == Some(labels.as_slice())
            {
                return Some((Configuration::Delta, proposed, 2));
            }
        }
        return None;
    }
    let (configuration, phases) = match (delta, map.len()) {
        // A single native branch label A/B/C denotes AB/BC/CA.
        (true, 1) => {
            let other = match map[0].as_str() {
                "1" => "2",
                "2" => "3",
                "3" => "1",
                _ => return None,
            };
            map.push(other.to_owned());
            (Configuration::SinglePhase, 1)
        }
        // A machine terminal may name both physical conductors.
        (true, 2) => (Configuration::SinglePhase, 1),
        (true, n) => (Configuration::Delta, n),
        (false, n) => {
            map.push(powerio_core::cim::NEUTRAL_TERMINAL.to_owned());
            (
                if n == 1 {
                    Configuration::SinglePhase
                } else {
                    Configuration::Wye
                },
                n,
            )
        }
    };
    Some((configuration, map, phases))
}

fn hot_terminals(letters: &[String]) -> Vec<String> {
    letters_to_terminals(letters)
        .into_iter()
        .filter(|t| !crate::cim::is_wire_neutral(t))
        .collect()
}

/// The continuous (norm) and short-duration (emergency) current limits and
/// the low/high voltage limits of an `OperationalLimitSet`, distinguished by
/// each value's `OperationalLimitType` direction and acceptable duration
/// (the upstream converters use 5e9 s for continuous limits).
#[derive(Default)]
struct Limits {
    norm_amps: Option<f64>,
    emerg_amps: Option<f64>,
    v_low: Option<f64>,
    v_high: Option<f64>,
}

fn limit_set(doc: &Doc, set_name: &str) -> Limits {
    let mut out = Limits::default();
    let Some(set) = doc
        .of_kind("OperationalLimitSet")
        .find(|o| o.name == set_name)
    else {
        return out;
    };
    let Some(Value::Array(values)) = set.props.get("OperationalLimitSet.OperationalLimitValue")
    else {
        return out;
    };
    for value in values {
        let Some(value) = value.as_object() else {
            continue;
        };
        let kind = value
            .get("Ravens.cimObjectType")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let ty = value
            .get("OperationalLimit.OperationalLimitType")
            .and_then(|p| doc.resolve(p));
        let direction = ty
            .and_then(|t| fstr(t, "OperationalLimitType.direction"))
            .map(kind_suffix)
            .unwrap_or_default();
        let continuous = ty
            .and_then(|t| fnum(t, "OperationalLimitType.acceptableDuration"))
            .is_none_or(|d| d >= 1e9);
        match kind {
            "CurrentLimit" => {
                let amps = value.get("CurrentLimit.value").and_then(Value::as_f64);
                if continuous {
                    out.norm_amps = out.norm_amps.or(amps);
                } else {
                    out.emerg_amps = out.emerg_amps.or(amps);
                }
            }
            "VoltageLimit" => {
                let volts = value.get("VoltageLimit.value").and_then(Value::as_f64);
                match direction {
                    "low" => out.v_low = out.v_low.or(volts),
                    "high" => out.v_high = out.v_high.or(volts),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    out
}

fn reject_balanced(doc: &Doc) -> Result<()> {
    let found: Vec<&str> = powerio_core::cim::ravens::BALANCED_MARKERS
        .iter()
        .filter(|t| doc.objects.iter().any(|o| &o.kind == *t))
        .copied()
        .collect();
    if found.is_empty() {
        return Ok(());
    }
    Err(Error::Json {
        format: FMT,
        message: format!(
            "document carries balanced transmission-profile objects ({}); the multiconductor \
             distribution reader would invent per-phase detail. Balanced MG-RAVENS documents \
             are read by the transmission hub in the `powerio` crate",
            found.join(", ")
        ),
    })
}

/// Raw ohms and loss tests cannot become percentages without their stated
/// bases. Refuse the active transformer before constructing an ideal value.
fn validate_transformer_bases(name: &str, ends: &BTreeMap<u64, &Map<String, Value>>) -> Result<()> {
    let nonzero = |record: &Map<String, Value>, field: &str| {
        record
            .get(field)
            .and_then(Value::as_f64)
            .is_some_and(|value| value != 0.0)
    };
    let mut needs_winding_base = false;
    for (num, end) in ends {
        needs_winding_base |= nonzero(end, "TransformerEndInfo.r");
        for (tests, field) in [
            (
                "TransformerEndInfo.EnergisedEndShortCircuitTests",
                "ShortCircuitTest.leakageImpedance",
            ),
            (
                "TransformerEndInfo.EnergisedEndNoLoadTests",
                "NoLoadTest.loss",
            ),
        ] {
            for test in end
                .get(tests)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_object)
            {
                needs_winding_base |=
                    nonzero(test, field) || nonzero(test, "NoLoadTest.excitingCurrent");
                if !nonzero(test, field) {
                    continue;
                }
                let power = match test.get("TransformerTest.basePower") {
                    Some(value) => value.as_f64(),
                    None if field == "ShortCircuitTest.leakageImpedance" => {
                        end.get("TransformerEndInfo.ratedS").and_then(Value::as_f64)
                    }
                    None => None,
                };
                let usable = power.is_some_and(|power| {
                    power.is_finite()
                        && power > 0.0
                        && (field != "ShortCircuitTest.leakageImpedance"
                            || end
                                .get("TransformerEndInfo.ratedU")
                                .and_then(Value::as_f64)
                                .and_then(|v| crate::electrical::calc_impedance_base(v, power))
                                .is_some_and(|base| base.is_finite() && base > 0.0))
                });
                if !usable {
                    return Err(Error::FormatRead {
                        format: FMT,
                        message: format!(
                            "transformer tank {name}: end {num} cannot preserve {field} without a positive finite TransformerTest.basePower and usable impedance base"
                        ),
                    });
                }
            }
        }
    }
    if needs_winding_base {
        for (num, end) in ends {
            let voltage = end.get("TransformerEndInfo.ratedU").and_then(Value::as_f64);
            let power = end.get("TransformerEndInfo.ratedS").and_then(Value::as_f64);
            let base = voltage
                .zip(power)
                .and_then(|(v, s)| crate::electrical::calc_impedance_base(v, s));
            if !base.is_some_and(|base| base.is_finite() && base > 0.0) {
                return Err(Error::FormatRead {
                    format: FMT,
                    message: format!(
                        "transformer tank {name}: end {num} cannot preserve transformer impedance (TransformerEndInfo.r, leakage or no-load test) without positive finite TransformerEndInfo.ratedU and TransformerEndInfo.ratedS"
                    ),
                });
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Mapper
// ---------------------------------------------------------------------------

struct Mapper<'a> {
    doc: &'a Doc,
    companion: Option<&'a Companion>,
    net: MulticonductorNetwork,
    /// The reader's findings, flushed into the caller's collector once the
    /// parse is done.
    diagnostics: crate::diagnostics::Diagnostics,
    /// Terminal numbers each connectivity node was seen with.
    node_terminals: BTreeMap<String, BTreeSet<u8>>,
    node_grounded: BTreeSet<String>,
    /// Grounded terminals a `Ground` states per connectivity node.
    node_grounds: BTreeMap<String, Vec<String>>,
    mapped_taps: BTreeSet<String>,
    /// Concrete kinds a typed mapping claimed (nested helpers included).
    consumed: BTreeSet<&'static str>,
    /// Single phase wye loads stating `grounded` false: (load index, node).
    ungrounded_single_phase: Vec<(usize, String)>,
}

impl Mapper<'_> {
    /// Inactive equipment contributes no network equation. Retain its native
    /// object for canonical RAVENS output instead of turning it on implicitly.
    fn inactive(&mut self, obj: &Obj) -> bool {
        fn unsupported_phase(value: &Value) -> bool {
            match value {
                Value::Object(map) => map.iter().any(|(key, v)| {
                    (matches!(
                        key.rsplit('.').next(),
                        Some("phases" | "phase" | "orderedPhases" | "phaseSide1" | "phaseSide2")
                    ) && v
                        .as_str()
                        .is_some_and(|s| kind_suffix(s).contains(['X', 'Y'])))
                        || unsupported_phase(v)
                }),
                Value::Array(items) => items.iter().any(unsupported_phase),
                _ => false,
            }
        }
        if fbool(obj, "Equipment.inService") == Some(false) {
            self.keep_untyped(obj, "equipment is out of service");
            self.preserve_dependencies(obj);
            true
        } else if unsupported_phase(&Value::Object(obj.props.clone())) {
            self.keep_unresolved(
                obj,
                "unspecified X/Y phase identity has no wire-coordinate mapping",
            );
            self.preserve_dependencies(obj);
            true
        } else {
            false
        }
    }

    /// An inactive equipment record still refers to catalog/response data.
    /// Retain those native records too; otherwise canonical output would
    /// contain dangling pointers after omitting its active typed projection.
    fn preserve_dependencies(&mut self, obj: &Obj) {
        fn pointers(value: &Value, out: &mut Vec<Value>) {
            if pointer_parts(value).is_some() {
                out.push(value.clone());
            }
            match value {
                Value::Object(map) => {
                    for v in map.values() {
                        pointers(v, out);
                    }
                }
                Value::Array(items) => {
                    for v in items {
                        pointers(v, out);
                    }
                }
                _ => {}
            }
        }
        let mut queue = Vec::new();
        pointers(&Value::Object(obj.props.clone()), &mut queue);
        let mut visited = BTreeSet::new();
        while let Some(pointer) = queue.pop() {
            let Some(target) = self.doc.resolve(&pointer) else {
                continue;
            };
            if !visited.insert((target.kind.clone(), target.name.clone())) {
                continue;
            }
            pointers(&Value::Object(target.props.clone()), &mut queue);
            if target.nested
                || matches!(
                    target.kind.as_str(),
                    "ConnectivityNode" | "ACLineSegment" | "EnergySource" | "EnergyConsumer"
                )
            {
                continue;
            }
            if !self
                .net
                .untyped_objects()
                .iter()
                .any(|u| u.class == target.kind && u.name == target.name)
            {
                self.push_untyped(target);
            }
        }
    }

    fn warn(&mut self, info: &'static crate::diagnostics::DiagnosticInfo, msg: impl Into<String>) {
        self.diagnostics.push(info, msg);
    }

    fn defaulted(&mut self, class: &str, name: &str, field: &'static str) {
        self.net
            .defaulted_mut()
            .entry(format!("{class}.{name}"))
            .or_default()
            .push(field);
    }

    fn claim(&mut self, kinds: &[&'static str]) {
        self.consumed.extend(kinds.iter().copied());
    }

    fn use_terminals(&mut self, node: &str, terminals: &[String]) {
        let entry = self.node_terminals.entry(node.to_owned()).or_default();
        for t in terminals {
            if let Ok(n) = t.parse::<u8>() {
                entry.insert(n);
            }
        }
    }

    fn ground_node(&mut self, node: &str) {
        self.node_terminals
            .entry(node.to_owned())
            .or_default()
            .insert(4);
        self.node_grounded.insert(node.to_owned());
    }

    /// The nominal (line-to-line) voltage of the equipment's
    /// `ConductingEquipment.BaseVoltage` pointer, if any.
    fn base_voltage(&self, obj: &Obj) -> Option<f64> {
        let base = obj.props.get("ConductingEquipment.BaseVoltage")?;
        fnum(self.doc.resolve(base)?, "BaseVoltage.nominalVoltage")
    }

    fn run(&mut self) -> Result<()> {
        self.claim(&[
            "IEC61970CIMVersion",
            "RavensVersion",
            "ConnectivityNode",
            "BaseVoltage",
            "Terminal",
            "OperationalLimitSet",
            "OperationalLimitType",
            "VoltageLimit",
            "CurrentLimit",
        ]);
        self.map_linecodes();
        self.map_lines();
        self.map_switches();
        self.map_loads();
        self.map_shunts();
        self.map_machines();
        self.map_power_electronics();
        self.map_sources();
        self.map_transformers()?;
        self.map_grounds();
        self.report_isolated_load_neutrals();
        self.finish_buses();
        self.preserve_unclaimed();
        Ok(())
    }

    /// Report single-phase wye loads whose neutral connects only to other
    /// such loads. A single load has an open circuit. Several loads can
    /// share a floating neutral and see different voltages from the source.
    fn report_isolated_load_neutrals(&mut self) {
        let pending = std::mem::take(&mut self.ungrounded_single_phase);
        if pending.is_empty() {
            return;
        }
        let single_phase: BTreeSet<usize> = pending.iter().map(|(index, _)| *index).collect();
        let net = &self.net;
        let connected_neutrals: BTreeSet<_> = net
            .lines()
            .iter()
            .flat_map(|l| {
                [
                    (&l.bus_from, &l.terminal_map_from),
                    (&l.bus_to, &l.terminal_map_to),
                ]
            })
            .chain(net.switches().iter().flat_map(|s| {
                [
                    (&s.bus_from, &s.terminal_map_from),
                    (&s.bus_to, &s.terminal_map_to),
                ]
            }))
            .chain(
                net.transformers()
                    .iter()
                    .flat_map(|t| t.windings.iter().map(|w| (&w.bus, &w.terminal_map))),
            )
            .chain(
                net.loads()
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !single_phase.contains(i))
                    .map(|(_, l)| (&l.bus, &l.terminal_map)),
            )
            .chain(net.generators().iter().map(|g| (&g.bus, &g.terminal_map)))
            .chain(net.ibrs().iter().map(|g| (&g.bus, &g.terminal_map)))
            .chain(net.shunts().iter().map(|g| (&g.bus, &g.terminal_map)))
            .chain(net.capacitors().iter().map(|g| (&g.bus, &g.terminal_map)))
            .chain(net.sources().iter().map(|g| (&g.bus, &g.terminal_map)))
            .filter(|(_, map)| map.iter().any(|t| crate::cim::is_wire_neutral(t)))
            .map(|(bus, _)| bus.to_ascii_lowercase())
            .collect();
        for (index, node) in pending {
            if connected_neutrals.contains(&node.to_ascii_lowercase())
                || self
                    .grounded_terminals(&node)
                    .iter()
                    .any(|t| crate::cim::is_wire_neutral(t))
            {
                continue;
            }
            let name = &self.net.loads()[index].name;
            self.warn(
                &C::READ_RAVENS_DIST_VALUE_CONFLICT,
                format!(
                    "load {name}: the input sets grounded=false. At bus {node}, only \
                     single-phase loads connect to this neutral. There is no ground connection \
                     or neutral wire here, so the voltage across the load can differ from its rating."
                ),
            );
        }
    }

    // ----- per-length impedance ------------------------------------------

    fn map_linecodes(&mut self) {
        self.claim(&["PerLengthPhaseImpedance", "PhaseImpedanceData"]);
        for obj in self.doc.sorted_of_kind("PerLengthPhaseImpedance") {
            let rows: Vec<(usize, usize, f64, f64, f64, f64)> = obj
                .props
                .get("PerLengthPhaseImpedance.PhaseImpedanceData")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|row| {
                            let row = row.as_object()?;
                            let at = |key: &str| row.get(key).and_then(Value::as_f64);
                            let i = at("PhaseImpedanceData.row")? as usize;
                            let j = at("PhaseImpedanceData.column")? as usize;
                            Some((
                                i,
                                j,
                                at("PhaseImpedanceData.r").unwrap_or(0.0),
                                at("PhaseImpedanceData.x").unwrap_or(0.0),
                                at("PhaseImpedanceData.b").unwrap_or(0.0),
                                at("PhaseImpedanceData.g").unwrap_or(0.0),
                            ))
                        })
                        .collect()
                })
                .unwrap_or_default();
            let n = fnum(obj, "PerLengthPhaseImpedance.conductorCount").map_or_else(
                || rows.iter().map(|&(i, j, ..)| i.max(j)).max().unwrap_or(0),
                |c| c as usize,
            );
            if n == 0 {
                let name = obj.name.clone();
                self.warn(
                    &C::READ_RAVENS_DIST_RECORD_DROPPED,
                    format!("PerLengthPhaseImpedance {name}: no impedance rows; linecode skipped"),
                );
                continue;
            }
            let zero: ConductorMatrix = vec![vec![0.0; n]; n];
            let (mut r_mat, mut x_mat, mut b_mat, mut g_mat) =
                (zero.clone(), zero.clone(), zero.clone(), zero);
            for &(row, col, rv, xv, bv, gv) in &rows {
                if row == 0 || col == 0 || row > n || col > n {
                    continue;
                }
                let (row, col) = (row - 1, col - 1);
                for (m, v) in [
                    (&mut r_mat, rv),
                    (&mut x_mat, xv),
                    (&mut b_mat, bv),
                    (&mut g_mat, gv),
                ] {
                    m[row][col] = v;
                    m[col][row] = v;
                }
            }
            // The π-model shunt halves at each end; division by two is exact,
            // so the writer's `b_from + b_to` reproduces the source bits.
            let half = |m: &ConductorMatrix| -> ConductorMatrix {
                m.iter()
                    .map(|row| row.iter().map(|v| v / 2.0).collect())
                    .collect()
            };
            let mut code = DistLineCode::new(obj.name.clone(), r_mat, x_mat);
            code.n_conductors = n;
            code.b_from = half(&b_mat);
            code.b_to = half(&b_mat);
            code.g_from = half(&g_mat);
            code.g_to = half(&g_mat);
            code.extras = extras_with_mrid(obj);
            self.net.line_codes_mut().push(code);
        }
    }

    // ----- lines ----------------------------------------------------------

    #[allow(clippy::too_many_lines)] // one segment maps in one pass: terminals, phases, ampacity
    fn map_lines(&mut self) {
        self.claim(&["ACLineSegment", "ACLineSegmentPhase"]);
        let mut computed = 0_usize;
        for obj in self.doc.sorted_of_kind("ACLineSegment") {
            if self.inactive(obj) {
                continue;
            }
            let name = obj.name.clone();
            let terminals = terminal_entries(&obj.props);
            let (Some(from), Some(to)) = (terminals.first(), terminals.get(1)) else {
                self.keep_unresolved(obj, "fewer than two terminals");
                continue;
            };
            // Conductor order: the ACLineSegmentPhase records in sequence
            // order, else the terminal's phase code.
            let mut phase_rows: Vec<(u64, String, &Map<String, Value>)> = obj
                .props
                .get("ACLineSegment.ACLineSegmentPhase")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|p| {
                            let p = p.as_object()?;
                            let seq = p
                                .get("ACLineSegmentPhase.sequenceNumber")
                                .and_then(Value::as_u64)
                                .unwrap_or(1);
                            let letter = p
                                .get("ACLineSegmentPhase.phase")
                                .and_then(Value::as_str)
                                .map(kind_suffix)?;
                            Some((seq, letter.to_owned(), p))
                        })
                        .collect()
                })
                .unwrap_or_default();
            phase_rows.sort_by_key(|(seq, ..)| *seq);
            // Keep a connected neutral in the line impedance matrix. Kron-reduce
            // any other neutral when computing impedance from the conductor positions.
            let terminal_neutral = from.phases.iter().any(|p| p == "N");
            let code_name = match obj
                .props
                .get("ACLineSegment.PerLengthImpedance")
                .and_then(pointer_name)
            {
                Some(code) => code.to_owned(),
                None => match self.line_code_from_conductors(
                    obj,
                    &phase_rows,
                    from,
                    to,
                    terminal_neutral,
                ) {
                    Ok(code) => {
                        computed += 1;
                        if !terminal_neutral {
                            phase_rows.retain(|(_, letter, _)| letter != "N");
                        }
                        code
                    }
                    Err(why) => {
                        self.keep_unresolved(obj, &why);
                        self.preserve_dependencies(obj);
                        continue;
                    }
                },
            };
            let letters: Vec<String> = if phase_rows.is_empty() {
                from.phases.clone()
            } else {
                phase_rows.into_iter().map(|(_, l, _)| l).collect()
            };
            // Every conductor, the neutral included: a four wire segment
            // has four `ACLineSegmentPhase` records.
            let mut map = letters_to_terminals(&letters);
            if map.is_empty() {
                let n = self
                    .net
                    .linecode(&code_name)
                    .map_or(3, |c| c.n_conductors.min(3));
                map = (1..=n).map(|k| k.to_string()).collect();
                self.defaulted("line", &name, "phases");
            }

            let length = f_or(obj, "Conductor.length", 1.0);
            if fnum(obj, "Conductor.length").is_none() {
                self.defaulted("line", &name, "length");
            }

            // Ampacity: the emergency limit is the model's `i_max` (the
            // dss reader's convention); the continuous limit rides in the
            // line's extras as `normamps`.
            let mut extras = extras_with_mrid(obj);
            let mut i_max = None;
            if let Some(set) = &from.limit_set {
                let set_name = set.clone();
                let limits = limit_set(self.doc, &set_name);
                if let Some(norm) = limits.norm_amps {
                    extras.insert("normamps".into(), norm.into());
                }
                if let Some(emerg) = limits.emerg_amps {
                    // Limits belong to the segment. A shared linecode default
                    // would hand this limit to every unrated segment on the
                    // same code, so it stays on the line.
                    i_max = Some(vec![emerg; map.len()]);
                }
            }

            // The to terminal's own phase code, when it names as many
            // phases, is that end's map (a lateral landing on another phase);
            // otherwise both ends share the conductor order.
            let map_to = {
                let own = letters_to_terminals(&to.phases);
                // PhaseCode is a set, not an ordering of impedance rows.
                // A segment phase names the same conductor at both ends.
                if own.iter().collect::<BTreeSet<_>>() == map.iter().collect::<BTreeSet<_>>() {
                    map.clone()
                } else if !own.is_empty() && own.len() == map.len() {
                    own
                } else {
                    map.clone()
                }
            };
            self.use_terminals(&from.node, &map);
            self.use_terminals(&to.node, &map_to);
            let mut line = DistLine::new(
                name,
                from.node.clone(),
                to.node.clone(),
                map,
                map_to,
                code_name,
                length,
            );
            line.i_max = i_max;
            line.extras = extras;
            self.net.lines_mut().push(line);
        }
        if computed > 0 {
            self.warn(
                &C::READ_RAVENS_DIST_VALUE_DEFAULTED,
                format!(
                    "{computed} ACLineSegment(s) use impedance calculated from conductor properties and spacing; \
                     MG-RAVENS states no earth model, so OpenDSS's default (Deri, 100 ohm-m) \
                     applies"
                ),
            );
        }
    }

    /// The line code of a segment with no `PerLengthImpedance`, computed from
    /// its `WireSpacingInfo` and the conductor specification for each phase by
    /// [`crate::cim::wire_info::segment_impedance`]. `phases` are the
    /// segment's phase records in conductor order; a neutral is Kron reduced
    /// unless `terminal_neutral`. The error says why the impedance is
    /// unknown.
    fn line_code_from_conductors(
        &mut self,
        obj: &Obj,
        phases: &[(u64, String, &Map<String, Value>)],
        from: &TerminalEntry,
        to: &TerminalEntry,
        terminal_neutral: bool,
    ) -> std::result::Result<String, String> {
        use crate::cim::wire_info::{
            CATALOG_CLASSES, Catalog, Conductor, MissingNeutrals, segment_impedance_with_neutrals,
        };
        let number = |v: &Value| v.as_f64().or_else(|| v.as_str()?.trim().parse().ok());
        let spacing = obj
            .props
            .get("ACLineSegment.WireSpacingInfo")
            .or_else(|| obj.props.get("PowerSystemResource.AssetDatasheet"))
            .and_then(|p| self.doc.resolve(p))
            .filter(|s| s.kind == "WireSpacingInfo")
            .ok_or("no PerLengthImpedance and no WireSpacingInfo; its impedance is unknown")?;
        let records = wire_positions(spacing);
        if phases.is_empty() {
            return Err(
                "names a WireSpacingInfo but no ACLineSegmentPhase naming its wires".into(),
            );
        }
        let conductors: Vec<Conductor> = phases
            .iter()
            .map(|(_, letter, phase)| {
                let label = phase
                    .get("IdentifiedObject.name")
                    .and_then(Value::as_str)
                    .map_or_else(|| format!("{} {letter}", obj.name), str::to_owned);
                let catalog = phase
                    .get("PowerSystemResource.AssetDatasheet")
                    .and_then(|p| self.doc.resolve(p))
                    .filter(|info| CATALOG_CLASSES.contains(&info.kind.as_str()))
                    .map(|info| Catalog {
                        label: info.name.clone(),
                        class: info.kind.clone(),
                        value: Box::new(move |key| info.props.get(key).and_then(number)),
                    });
                Conductor {
                    label,
                    sequence: phase
                        .get("ACLineSegmentPhase.sequenceNumber")
                        .and_then(number),
                    catalog,
                    reduced: letter == "N" && !terminal_neutral,
                }
            })
            .collect();
        let mut supplied = Vec::new();
        let mut complete = |positions: &BTreeMap<u32, (f64, f64)>, missing: &[u32]| {
            let companion = self.companion.ok_or("no OpenDSS companion")?;
            let segment = companion_segment(self.doc, obj, &spacing.name, phases, from, to)?;
            let neutrals = companion.neutrals(&segment, positions, missing)?;
            let wires = neutrals
                .into_iter()
                .zip(missing)
                .map(|((name, wire), number)| {
                    supplied.push(format!("position {number} = {name}"));
                    wire
                })
                .collect();
            Ok(wires)
        };
        let supplement = self
            .companion
            .is_some()
            .then_some(&mut complete as &mut MissingNeutrals<'_>);
        let impedance = segment_impedance_with_neutrals(
            &spacing.name,
            &records,
            &conductors,
            self.net.base_frequency(),
            supplement,
        )?;
        if !supplied.is_empty() {
            self.warn(
                &C::READ_RAVENS_DIST_NEUTRAL_FROM_OPENDSS,
                format!(
                    "ACLineSegment {} uses the OpenDSS companion's neutral assignment: {}",
                    obj.name,
                    supplied.join(", ")
                ),
            );
        }
        for note in &impedance.notes {
            self.warn(
                &C::READ_RAVENS_DIST_VALUE_DEFAULTED,
                format!("ACLineSegment {}: {note}", obj.name),
            );
        }
        let name = crate::cim::wire_info::line_code_name(&obj.name, |candidate| {
            self.net.linecode(candidate).is_some()
        });
        self.net
            .line_codes_mut()
            .push(impedance.line_code(name.clone()));
        Ok(name)
    }

    // ----- switches -------------------------------------------------------

    fn map_switches(&mut self) {
        self.claim(super::SWITCH_CLASSES);
        self.claim(&["SwitchPhase"]);
        let mut switches: Vec<&Obj> = super::SWITCH_CLASSES
            .iter()
            .flat_map(|k| self.doc.of_kind(k))
            .collect();
        switches.sort_by_key(|o| natural_key(&o.name));
        for obj in switches {
            if self.inactive(obj) {
                continue;
            }
            let name = obj.name.clone();
            let terminals = terminal_entries(&obj.props);
            let (Some(from), Some(to)) = (terminals.first(), terminals.get(1)) else {
                self.keep_unresolved(obj, "fewer than two terminals");
                continue;
            };
            // Per-phase side mappings when the document has them.
            let sides: Vec<(String, String)> = obj
                .props
                .get("Switch.SwitchPhase")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|p| {
                            let p = p.as_object()?;
                            let side = |key: &str| {
                                p.get(key)
                                    .and_then(Value::as_str)
                                    .map(kind_suffix)
                                    .and_then(phase_terminal)
                                    .map(str::to_owned)
                            };
                            Some((
                                side("SwitchPhase.phaseSide1")?,
                                side("SwitchPhase.phaseSide2")?,
                            ))
                        })
                        .collect()
                })
                .unwrap_or_default();
            let (map_from, map_to) = if sides.is_empty() {
                (
                    letters_to_terminals(&from.phases),
                    letters_to_terminals(&to.phases),
                )
            } else {
                sides.into_iter().unzip()
            };
            let (map_from, map_to) = if map_from.is_empty() || map_to.is_empty() {
                self.defaulted("switch", &name, "phases");
                let all = vec!["1".to_owned(), "2".to_owned(), "3".to_owned()];
                (all.clone(), all)
            } else {
                (map_from, map_to)
            };

            let open = fbool(obj, "Switch.open").unwrap_or(false);
            let mut extras = extras_with_mrid(obj);
            if obj.kind != "Switch" {
                extras.insert(super::SWITCH_CLASS_KEY.into(), obj.kind.clone().into());
            }
            if let Some(normal) = fbool(obj, "Switch.normalOpen")
                && normal != open
            {
                extras.insert(NORMAL_OPEN_KEY.into(), normal.into());
            }
            let i_max = from
                .limit_set
                .as_deref()
                .map(|set| limit_set(self.doc, set))
                .and_then(|l| {
                    if let Some(norm) = l.norm_amps {
                        extras.insert("normamps".into(), norm.into());
                    }
                    l.emerg_amps
                })
                .map(|amps| vec![amps; map_from.len()]);

            self.use_terminals(&from.node, &map_from);
            self.use_terminals(&to.node, &map_to);
            let mut switch = DistSwitch::new(
                name,
                from.node.clone(),
                to.node.clone(),
                map_from,
                map_to,
                open,
            );
            switch.i_max = i_max;
            switch.extras = extras;
            self.net.switches_mut().push(switch);
        }
    }

    // ----- loads ----------------------------------------------------------

    #[allow(clippy::too_many_lines)] // one load maps in one pass: powers, phases, response, profile
    fn map_loads(&mut self) {
        // `EnergyConnectionProfile` is consumed into the load's dss-profile
        // extras (and regenerated from them on write), so it is claimed here
        // rather than preserved untyped — otherwise the write side would
        // emit it twice. The `EnergyConsumerSchedule` load shapes it names
        // are not modeled and stay untyped for the round trip.
        self.claim(&[
            "EnergyConsumer",
            "EnergyConsumerPhase",
            "LoadResponseCharacteristic",
            "EnergyConnectionProfile",
        ]);
        let mut profiles: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for profile in self.doc.of_kind("EnergyConnectionProfile") {
            for schedule in super::profile_schedules(&profile.props).collect::<BTreeSet<_>>() {
                profiles.entry(schedule).or_default().push(profile);
            }
        }
        for obj in self.doc.sorted_of_kind("EnergyConsumer") {
            if self.inactive(obj) {
                continue;
            }
            let name = obj.name.clone();
            let terminals = terminal_entries(&obj.props);
            let Some(at) = terminals.first() else {
                self.keep_untyped(obj, "no terminal");
                continue;
            };

            // Per-phase powers off the phase objects, kept in the document's
            // array order (a delta load's phase order is meaningful and the
            // writer emits it in terminal-map order); totals split evenly
            // when a document carries no phases.
            let mut per_phase: Vec<(String, f64, f64)> = obj
                .props
                .get("EnergyConsumer.EnergyConsumerPhase")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|p| {
                            let p = p.as_object()?;
                            let letter = p
                                .get("EnergyConsumerPhase.phase")
                                .and_then(Value::as_str)
                                .map(kind_suffix)?;
                            let terminal = phase_terminal(letter)?.to_owned();
                            Some((
                                terminal,
                                p.get("EnergyConsumerPhase.p")
                                    .and_then(Value::as_f64)
                                    .unwrap_or(0.0),
                                p.get("EnergyConsumerPhase.q")
                                    .and_then(Value::as_f64)
                                    .unwrap_or(0.0),
                            ))
                        })
                        .collect()
                })
                .unwrap_or_default();
            let had_powers = !per_phase.is_empty() || fnum(obj, "EnergyConsumer.p").is_some();
            if per_phase.is_empty() {
                let hot = hot_terminals(&at.phases);
                let hot = if hot.is_empty() {
                    self.defaulted("load", &name, "phases");
                    vec!["1".to_owned(), "2".to_owned(), "3".to_owned()]
                } else {
                    hot
                };
                let n = hot.len() as f64;
                let (p, q) = (
                    f_or(obj, "EnergyConsumer.p", 0.0) / n,
                    f_or(obj, "EnergyConsumer.q", 0.0) / n,
                );
                per_phase = hot.into_iter().map(|t| (t, p, q)).collect();
            }
            let phases = per_phase.len();

            let conn = fstr(obj, "EnergyConsumer.phaseConnection").map_or("Y", kind_suffix);
            let delta = conn == "D";
            // One phase is `SinglePhase` whether it returns on the neutral
            // or spans two phase conductors, as the dss reader states it.
            let configuration = if phases == 1 {
                Configuration::SinglePhase
            } else if delta {
                Configuration::Delta
            } else {
                Configuration::Wye
            };
            let grounded = fbool(obj, "EnergyConsumer.grounded").unwrap_or(!delta);

            let mut map: Vec<String> = per_phase.iter().map(|(t, ..)| t.clone()).collect();
            if delta && phases == 1 {
                // Native OpenDSS RAVENS labels delta branches A=AB, B=BC,
                // C=CA. Older PowerIO output instead named both conductors
                // on the Terminal; accept that unambiguous form as well.
                let pair = hot_terminals(&at.phases);
                if pair.len() == 2 {
                    map = pair;
                } else {
                    map = match map.first().map(String::as_str) {
                        Some("1") => vec!["1".into(), "2".into()],
                        Some("2") => vec!["2".into(), "3".into()],
                        Some("3") => vec!["3".into(), "1".into()],
                        _ => {
                            self.keep_unresolved(obj, "unresolvable delta branch");
                            continue;
                        }
                    };
                }
            } else if delta {
                // Preserve phase-power array order while finding conductor
                // order whose successive edges are the named branches.
                let permutations = [
                    [1, 2, 3],
                    [1, 3, 2],
                    [2, 1, 3],
                    [2, 3, 1],
                    [3, 1, 2],
                    [3, 2, 1],
                ];
                let candidate = permutations.into_iter().find(|p| {
                    per_phase.iter().enumerate().all(|(i, (label, ..))| {
                        let (a, b) = (p[i % 3], p[(i + 1) % 3]);
                        let branch = match (a.min(b), a.max(b)) {
                            (1, 2) => "1",
                            (2, 3) => "2",
                            _ => "3",
                        };
                        label == branch
                    })
                });
                if let Some(order) = candidate {
                    map = order.iter().map(ToString::to_string).collect();
                } else {
                    self.keep_unresolved(obj, "unresolvable delta branches");
                    continue;
                }
            } else if !delta {
                // A wye load returns on the neutral terminal; `grounded`
                // says whether that neutral is grounded at the node.
                map.push(powerio_core::cim::NEUTRAL_TERMINAL.to_owned());
                if grounded {
                    self.ground_node(&at.node);
                } else if phases == 1 {
                    self.ungrounded_single_phase
                        .push((self.net.loads().len(), at.node.clone()));
                }
            }

            let base = self.base_voltage(obj);
            let v_phase = base.map(|b| {
                if delta {
                    b
                } else {
                    crate::electrical::calc_wye_phase_voltage(b)
                }
            });
            let v_nom = if let Some(v) = v_phase {
                vec![v; phases]
            } else {
                self.warn(
                    &C::READ_RAVENS_DIST_VALUE_DEFAULTED,
                    format!("load {name}: no BaseVoltage; nominal voltage left unset"),
                );
                Vec::new()
            };
            let voltage_model = self.load_voltage_model(obj, v_nom);
            if !had_powers {
                self.defaulted("load", &name, "kw");
            }

            let mut extras = extras_with_mrid(obj);
            if let Some(b) = base {
                // dss `kv` semantics: line-to-neutral for one phase, line-to-line
                // otherwise. Derived from the BaseVoltage, so recorded as such.
                let kv = if phases == 1 && !delta {
                    crate::electrical::calc_wye_phase_voltage(b) / 1e3
                } else {
                    b / 1e3
                };
                extras.insert("kv".into(), kv.into());
                extras.insert("phases".into(), (phases as u64).into());
                self.defaulted("load", &name, "kv");
            }
            self.attach_profiles(obj, &profiles, &mut extras);

            self.use_terminals(&at.node, &map);
            let mut load = DistLoad::new(
                name,
                at.node.clone(),
                map,
                configuration,
                per_phase.iter().map(|&(_, p, _)| p).collect(),
                per_phase.iter().map(|&(_, _, q)| q).collect(),
            );
            load.voltage_model = voltage_model;
            load.extras = extras;
            self.net.loads_mut().push(load);
        }
    }

    /// `LoadResponseCharacteristic` → the typed voltage model: the three
    /// canonical 100% anchors map to the constant models, exponent records
    /// to the exponential model, and anything mixed to ZIP.
    #[allow(clippy::float_cmp)] // the anchors are the exact literals 100.0 / 0.0 by construction
    fn load_voltage_model(&mut self, obj: &Obj, v_nom: Vec<f64>) -> DistLoadVoltageModel {
        let Some(response) = obj
            .props
            .get("EnergyConsumer.LoadResponse")
            .and_then(|p| self.doc.resolve(p))
        else {
            self.defaulted("load", &obj.name, "model");
            return DistLoadVoltageModel::ConstantPower { v_nom };
        };
        let at = |key: &str| f_or(response, key, 0.0);
        if fbool(response, "LoadResponseCharacteristic.exponentModel").unwrap_or(false) {
            let n = v_nom.len().max(1);
            return DistLoadVoltageModel::Exponential {
                v_nom,
                gamma_p: vec![at("LoadResponseCharacteristic.pVoltageExponent"); n],
                gamma_q: vec![at("LoadResponseCharacteristic.qVoltageExponent"); n],
            };
        }
        let (pz, pi, pp) = (
            at("LoadResponseCharacteristic.pConstantImpedance"),
            at("LoadResponseCharacteristic.pConstantCurrent"),
            at("LoadResponseCharacteristic.pConstantPower"),
        );
        let (qz, qi, qp) = (
            at("LoadResponseCharacteristic.qConstantImpedance"),
            at("LoadResponseCharacteristic.qConstantCurrent"),
            at("LoadResponseCharacteristic.qConstantPower"),
        );
        let anchor = |v: f64, others: [f64; 2]| v == 100.0 && others.iter().all(|&o| o == 0.0);
        if anchor(pp, [pz, pi]) && anchor(qp, [qz, qi]) {
            DistLoadVoltageModel::ConstantPower { v_nom }
        } else if anchor(pz, [pp, pi]) && anchor(qz, [qp, qi]) {
            DistLoadVoltageModel::ConstantImpedance { v_nom }
        } else if anchor(pi, [pp, pz]) && anchor(qi, [qp, qz]) {
            DistLoadVoltageModel::ConstantCurrent { v_nom }
        } else {
            let n = v_nom.len().max(1);
            DistLoadVoltageModel::Zip {
                v_nom,
                alpha_z: vec![pz / 100.0; n],
                alpha_i: vec![pi / 100.0; n],
                alpha_p: vec![pp / 100.0; n],
                beta_z: vec![qz / 100.0; n],
                beta_i: vec![qi / 100.0; n],
                beta_p: vec![qp / 100.0; n],
            }
        }
    }

    /// `EnergyConnectionProfile.dssDaily`/`dssYearly`/`dssSpectrum` back onto
    /// the load's dss-property extras, matched through the `LoadProfile`
    /// schedule name (the upstream converter links them by name).
    fn attach_profiles(
        &mut self,
        obj: &Obj,
        profiles: &BTreeMap<&str, Vec<&Obj>>,
        extras: &mut Extras,
    ) {
        let Some(schedule) = obj
            .props
            .get("EnergyConsumer.LoadProfile")
            .and_then(pointer_name)
        else {
            return;
        };
        let Some(matches) = profiles.get(schedule) else {
            extras.insert("daily".into(), schedule.into());
            return;
        };
        if matches.len() > 1 {
            self.warn(&C::READ_RAVENS_DIST_FIELD_UNMAPPED,
                format!("load {}: schedule `{schedule}` matches multiple profile rows; only settings shared by all matches are applied", obj.name));
        }
        for (prop, key) in [
            ("EnergyConnectionProfile.dssDaily", "daily"),
            ("EnergyConnectionProfile.dssDuty", "duty"),
            ("EnergyConnectionProfile.dssLoadGrowth", "growth"),
            ("EnergyConnectionProfile.dssLoadCvrCurve", "cvrcurve"),
            ("EnergyConnectionProfile.dssYearly", "yearly"),
            ("EnergyConnectionProfile.dssSpectrum", "spectrum"),
        ] {
            if let Some(v) = fstr(matches[0], prop)
                && matches[1..]
                    .iter()
                    .all(|profile| fstr(profile, prop) == Some(v))
            {
                extras.insert(key.into(), v.into());
            }
        }
    }

    // ----- shunts ---------------------------------------------------------

    fn map_shunts(&mut self) {
        self.claim(&["LinearShuntCompensator"]);
        for obj in self.doc.sorted_of_kind("LinearShuntCompensator") {
            if self.inactive(obj) {
                continue;
            }
            let name = obj.name.clone();
            let terminals = terminal_entries(&obj.props);
            let Some(at) = terminals.first() else {
                self.keep_untyped(obj, "no terminal");
                continue;
            };
            // A shunt can sit on the neutral alone (a grounding bank), so the
            // terminal phase code is read neutral-inclusive; the writer emits
            // it the same way.
            let map = letters_to_terminals(&at.phases);
            let map = if map.is_empty() {
                self.defaulted("shunt", &name, "phases");
                vec!["1".to_owned(), "2".to_owned(), "3".to_owned()]
            } else {
                map
            };
            let n = map.len();
            let kind = fstr(obj, "ShuntCompensator.phaseConnection").map(kind_suffix);
            let delta = kind == Some("D");
            // `Yn`: the bank's neutral is grounded at its node.
            let grounded = kind == Some("Yn");
            let sections = fnum(obj, "ShuntCompensator.sections")
                .or_else(|| fnum(obj, "ShuntCompensator.normalSections"))
                .unwrap_or(1.0);
            let b_per_section = f_or(obj, "LinearShuntCompensator.bPerSection", 0.0);
            let g_per_section = f_or(obj, "LinearShuntCompensator.gPerSection", 0.0);
            let b0_per_section =
                fnum(obj, "LinearShuntCompensator.b0PerSection").unwrap_or(b_per_section);
            let g0_per_section =
                fnum(obj, "LinearShuntCompensator.g0PerSection").unwrap_or(g_per_section);
            let has_sequence_fields = obj
                .props
                .contains_key("LinearShuntCompensator.b0PerSection")
                || obj
                    .props
                    .contains_key("LinearShuntCompensator.g0PerSection");
            let has_phase_rows = obj
                .props
                .get("ShuntCompensator.ShuntCompensatorPhase")
                .and_then(Value::as_array)
                .is_some_and(|rows| !rows.is_empty());
            let b_phase = b_per_section * sections;
            let g_phase = g_per_section * sections;
            let b0_phase = b0_per_section * sections;
            let g0_phase = g0_per_section * sections;
            let legacy_delta_geometry_lost = delta
                && !has_phase_rows
                && (!has_sequence_fields
                    || (b_phase != 0.0 && b0_phase.to_bits() == b_phase.to_bits())
                    || (g_phase != 0.0 && g0_phase.to_bits() == g_phase.to_bits()));
            if legacy_delta_geometry_lost {
                self.warn(&C::READ_RAVENS_DIST_VALUE_COLLAPSED, format!("shunt {name}: delta connection has equal positive- and zero-sequence admittance; retained as a per-phase diagonal because its off-diagonal delta geometry cannot be reconstructed"));
            }
            let (Some(g), Some(b)) = (
                shunt_matrix(obj, &map, "g", g_phase, sections, delta),
                shunt_matrix(obj, &map, "b", b_phase, sections, delta),
            ) else {
                self.keep_unresolved(obj, "unrecognized shunt phase connection");
                continue;
            };

            let mut extras = extras_with_mrid(obj);
            let nom_u = fnum(obj, "ShuntCompensator.nomU");
            if let Some(nom_u) = nom_u {
                // The upstream converter emits `nomU = cap.kV * 1000` (opendss2xml
                // _add_LinearShuntCompensator), so nomU carries the dss `kv`
                // directly — line-to-line for a multi-phase bank, line-to-neutral
                // for a single-phase one — and the dss kv is nomU/1000 for every
                // connection. bPerSection = 0.001·kvar/kV² is already the
                // per-conductor susceptance (the √3 from the line-to-line base
                // and the 1/phases from the per-phase split cancel), so the total
                // reactive power is bPerSection·nomU², with no per-phase factor.
                let kv = nom_u / 1e3;
                extras.insert("kv".into(), kv.into());
                extras.insert("phases".into(), (n as u64).into());
                extras.insert("kvar".into(), (b_phase * nom_u * nom_u / 1e3).into());
                self.defaulted("capacitor", &name, "kv");
                self.defaulted("capacitor", &name, "kvar");
            }
            if delta {
                extras.insert("conn".into(), "delta".into());
            } else if grounded {
                self.ground_node(&at.node);
            }

            self.use_terminals(&at.node, &map);
            let mut shunt = DistShunt::new(name, at.node.clone(), map, g, b);
            shunt.extras = extras;
            self.net.shunts_mut().push(shunt);
        }
    }

    // ----- rotating machines ---------------------------------------------

    fn map_machines(&mut self) {
        self.claim(&[
            "SynchronousMachine",
            "SynchronousMachinePhase",
            "AsynchronousMachine",
            "GeneratingUnit",
        ]);
        let mut machines: Vec<&Obj> = ["SynchronousMachine", "AsynchronousMachine"]
            .iter()
            .flat_map(|k| self.doc.of_kind(k))
            .collect();
        machines.sort_by_key(|o| natural_key(&o.name));
        for obj in machines {
            if self.inactive(obj) {
                continue;
            }
            let name = obj.name.clone();
            let terminals = terminal_entries(&obj.props);
            let Some(at) = terminals.first() else {
                self.keep_untyped(obj, "no terminal");
                continue;
            };
            let hot = hot_terminals(&at.phases);
            let hot = if hot.is_empty() {
                self.defaulted("generator", &name, "phases");
                vec!["1".to_owned(), "2".to_owned(), "3".to_owned()]
            } else {
                hot
            };
            let Some((configuration, map, phases)) = energy_connection(obj, hot) else {
                self.keep_unresolved(obj, "unresolvable energy connection");
                continue;
            };
            let per_phase = |total: f64| vec![total / phases as f64; phases];

            let mut extras = extras_with_mrid(obj);
            if let Some(rated_u) = fnum(obj, "RotatingMachine.ratedU") {
                extras.insert("kv".into(), (rated_u / 1e3).into());
                extras.insert("phases".into(), (phases as u64).into());
            }
            if let Some(rated_s) = fnum(obj, "RotatingMachine.ratedS") {
                extras.insert("kva".into(), (rated_s / 1e3).into());
            }

            // RotatingMachine.p/q are injection-negative in the CIM load
            // convention (the writer negates on the way out, matching the
            // upstream opendss2xml `-gen.kW`); undo it so DistGenerator holds
            // generation as positive watts. The maxQ/minQ bounds are not
            // negated.
            let phase_records = obj
                .props
                .get("SynchronousMachine.SynchronousMachinePhase")
                .and_then(Value::as_array);
            let dispatch = |field: &str| -> Option<Vec<f64>> {
                let total = fnum(obj, &format!("RotatingMachine.{field}"));
                let Some(rows) = phase_records else {
                    return Some(total.map_or_else(Vec::new, |v| per_phase(-v)));
                };
                let prop = format!("SynchronousMachinePhase.{field}");
                if !rows.iter().any(|row| row.get(&prop).is_some()) {
                    return Some(total.map_or_else(Vec::new, |v| per_phase(-v)));
                }
                let labels = super::channel_labels(configuration, &map, phases)?;
                labels
                    .into_iter()
                    .map(|label| {
                        let mut matching = rows.iter().filter(|row| {
                            row.get("SynchronousMachinePhase.phase")
                                .and_then(Value::as_str)
                                .is_some_and(|s| kind_suffix(s) == label)
                        });
                        let value = matching.next()?.get(&prop)?.as_f64()?;
                        matching.next().is_none().then_some(-value)
                    })
                    .collect()
            };
            let (Some(p), Some(q)) = (dispatch("p"), dispatch("q")) else {
                self.keep_unresolved(obj, "generator phase powers do not match its terminals");
                continue;
            };
            let mut machine =
                DistGenerator::new(name, at.node.clone(), map.clone(), configuration, p, q);
            machine.q_max = fnum(obj, "SynchronousMachine.maxQ").map(per_phase);
            machine.q_min = fnum(obj, "SynchronousMachine.minQ").map(per_phase);
            if let Some(Value::Object(unit)) = obj.props.get("RotatingMachine.GeneratingUnit") {
                machine.p_max = unit
                    .get("GeneratingUnit.maxOperatingP")
                    .and_then(Value::as_f64)
                    .map(per_phase);
                machine.p_min = unit
                    .get("GeneratingUnit.minOperatingP")
                    .and_then(Value::as_f64)
                    .map(per_phase);
            }
            machine.extras = extras;
            self.use_terminals(&at.node, &map);
            self.net.generators_mut().push(machine);
        }
    }

    // ----- power electronics (PV / storage) --------------------------------

    #[allow(clippy::too_many_lines)] // one connection maps in one pass: unit, ratings, limits
    fn map_power_electronics(&mut self) {
        self.claim(&[
            "PowerElectronicsConnection",
            "PhotoVoltaicUnit",
            "BatteryUnit",
            "BatteryUnitEfficiency",
        ]);
        for obj in self.doc.sorted_of_kind("PowerElectronicsConnection") {
            if self.inactive(obj) {
                continue;
            }
            let name = obj.name.clone();
            let terminals = terminal_entries(&obj.props);
            let Some(at) = terminals.first() else {
                self.keep_untyped(obj, "no terminal");
                continue;
            };
            let hot = hot_terminals(&at.phases);
            let hot = if hot.is_empty() {
                self.defaulted("pvsystem", &name, "phases");
                vec!["1".to_owned(), "2".to_owned(), "3".to_owned()]
            } else {
                hot
            };
            let Some((configuration, map, phases)) = energy_connection(obj, hot) else {
                self.keep_unresolved(obj, "unresolvable energy connection");
                continue;
            };
            let per_phase = |total: f64| vec![total / phases as f64; phases];

            let unit = obj
                .props
                .get("PowerElectronicsConnection.PowerElectronicsUnit")
                .and_then(Value::as_object);
            let unit_kind = unit
                .and_then(|u| u.get("Ravens.cimObjectType"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let prime_mover = match unit_kind {
                "PhotoVoltaicUnit" => IbrPrimeMover::Pv,
                "BatteryUnit" => IbrPrimeMover::Battery,
                _ => {
                    self.warn(
                        &C::READ_RAVENS_DIST_VALUE_SUBSTITUTED,
                        format!(
                            "power electronics {name}: unit type `{unit_kind}` is not typed; \
                         treated as a generic inverter"
                        ),
                    );
                    IbrPrimeMover::Generic
                }
            };

            let rated_s = f_or(obj, "PowerElectronicsConnection.ratedS", 0.0);
            let rated_u = fnum(obj, "PowerElectronicsConnection.ratedU");
            let topology = match configuration {
                Configuration::SinglePhase => IbrTopology::SinglePhase,
                Configuration::Delta => IbrTopology::ThreeLeg,
                Configuration::Wye => IbrTopology::FourLeg,
            };

            let mut extras = extras_with_mrid(obj);
            if let Some(u) = rated_u {
                extras.insert("kv".into(), (u / 1e3).into());
            }
            // PowerElectronicsConnection.q is injection-negative (the writer
            // negates it); undo it so the dss `kvar` setpoint is positive for
            // reactive generation.
            if let Some(q) = fnum(obj, "PowerElectronicsConnection.q") {
                extras.insert("kvar".into(), (-q / 1e3).into());
            }
            if let Some(unit) = unit {
                for (prop, key) in [
                    ("BatteryUnit.ratedE", "ravens_rated_e"),
                    ("BatteryUnit.storedE", "ravens_stored_e"),
                ] {
                    if let Some(v) = unit.get(prop) {
                        extras.insert(key.into(), v.clone());
                    }
                }
                if let Some(eff) = unit.get("BatteryUnit.BatteryUnitEfficiency") {
                    extras.insert("ravens_battery_efficiency".into(), eff.clone());
                }
            }

            let mut ibr = DistIbr::new(
                name,
                at.node.clone(),
                map.clone(),
                topology,
                prime_mover,
                per_phase(rated_s),
            );
            // PowerElectronicsConnection.p is injection-negative; undo it so
            // available active power is positive. maxQ/minQ are symmetric
            // bounds and pass through unnegated.
            ibr.p_avail = fnum(obj, "PowerElectronicsConnection.p").map(|p| -p);
            ibr.q_max = fnum(obj, "PowerElectronicsConnection.maxQ").map(per_phase);
            ibr.q_min = fnum(obj, "PowerElectronicsConnection.minQ").map(per_phase);
            if let Some(unit) = unit {
                ibr.p_max = unit
                    .get("PowerElectronicsUnit.maxP")
                    .and_then(Value::as_f64)
                    .map(per_phase);
                ibr.p_min = unit
                    .get("PowerElectronicsUnit.minP")
                    .and_then(Value::as_f64)
                    .map(per_phase);
            }
            // maxIFault is per-unit of rated current on the rated voltage.
            if let (Some(pu), Some(u)) =
                (fnum(obj, "PowerElectronicsConnection.maxIFault"), rated_u)
                && rated_s > 0.0
                && u > 0.0
            {
                let rated_amps = if phases == 1 {
                    rated_s / u
                } else {
                    crate::electrical::calc_line_current(rated_s, u, crate::electrical::SQRT_3)
                };
                ibr.i_max = Some(vec![pu * rated_amps; phases]);
            }
            ibr.extras = extras;
            self.use_terminals(&at.node, &map);
            self.net.ibrs_mut().push(ibr);
        }
    }

    // ----- sources ---------------------------------------------------------

    #[allow(clippy::too_many_lines)] // phasors and the exact series equivalent are mapped together
    fn map_sources(&mut self) {
        self.claim(&["EnergySource"]);
        for obj in self.doc.sorted_of_kind("EnergySource") {
            if self.inactive(obj) {
                continue;
            }
            let name = obj.name.clone();
            let terminals = terminal_entries(&obj.props);
            let Some(at) = terminals.first() else {
                self.keep_untyped(obj, "no terminal");
                continue;
            };
            if terminals.len() > 1 {
                self.keep_untyped(
                    obj,
                    "a non-earth source return needs a reference-terminal equivalent",
                );
                continue;
            }
            let hot = hot_terminals(&at.phases);
            let hot = if hot.is_empty() {
                self.defaulted("vsource", &name, "phases");
                vec!["1".to_owned(), "2".to_owned(), "3".to_owned()]
            } else {
                hot
            };
            let phases = hot.len();
            let n = phases as f64;

            let magnitude = f_or(obj, "EnergySource.voltageMagnitude", 0.0);
            let angle = f_or(obj, "EnergySource.voltageAngle", 0.0);
            // The dss vsource conversion: one phase takes the magnitude
            // outright, otherwise per-phase is the chord of the n-gon
            // (sqrt(3) at n = 3), and angles space at -tau/n wrapped to
            // (-pi, pi].
            let v_ln = if phases == 1 {
                magnitude
            } else {
                magnitude / crate::sequence::calc_polygon_chord(phases)
            };
            let v_magnitude = vec![v_ln; phases];
            let v_angle: Vec<f64> = (0..phases)
                .map(|k| {
                    let a = angle - std::f64::consts::TAU / n * k as f64;
                    let shifted = (a + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU);
                    if shifted <= 0.0 {
                        std::f64::consts::PI
                    } else {
                        shifted - std::f64::consts::PI
                    }
                })
                .collect();
            // The hot terminals carry the phasors, the way the dss reader
            // states a `Vsource`; a neutral the phase code names (a BMOPF
            // source stating its neutral at 0 V) comes back as a terminal at
            // 0 V. Grounding is a bus property the document does not state.
            let mut map = hot;
            let mut v_magnitude = v_magnitude;
            let mut v_angle = v_angle;
            if at.phases.iter().any(|l| l == "N") {
                map.push(powerio_core::cim::NEUTRAL_TERMINAL.to_owned());
                v_magnitude.push(0.0);
                v_angle.push(0.0);
            }

            let mut extras = extras_with_mrid(obj);
            let nominal = fnum(obj, "EnergySource.nominalVoltage");
            if let Some(nom) = nominal {
                extras.insert("basekv".into(), (nom / 1e3).into());
                let pu = if nom > 0.0 { magnitude / nom } else { 1.0 };
                if (pu - 1.0).abs() > 0.0 {
                    extras.insert("pu".into(), pu.into());
                }
            }
            extras.insert("angle".into(), angle.to_degrees().into());
            self.use_terminals(&at.node, &map);
            let mut source_bus = at.node.clone();
            let r1 = f_or(obj, "EnergySource.r", 0.0);
            let x1 = f_or(obj, "EnergySource.x", 0.0);
            let r0 = f_or(obj, "EnergySource.r0", r1);
            let x0 = f_or(obj, "EnergySource.x0", x1);
            if [r1, x1, r0, x0].iter().any(|z| *z != 0.0) {
                // The ideal constraint belongs behind Zabc, not at the feeder
                // port. Z2=Z1 in the RAVENS/OpenDSS source profile, hence the
                // diagonal (Z0+2Z1)/3 and mutual (Z0-Z1)/3, also for a subset
                // of phases. Extras must not reapply this impedance on write.
                let unique = |stem: String, occupied: &BTreeSet<String>| {
                    let mut candidate = stem.clone();
                    let mut suffix = 1;
                    while occupied
                        .iter()
                        .any(|name| name.eq_ignore_ascii_case(&candidate))
                    {
                        candidate = format!("{stem}_{suffix}");
                        suffix += 1;
                    }
                    candidate
                };
                let occupied: BTreeSet<String> = self
                    .doc
                    .objects
                    .iter()
                    .map(|o| o.name.clone())
                    .chain(self.node_terminals.keys().cloned())
                    .collect();
                source_bus = unique(format!("_pio_ravens_{name}_emf"), &occupied);
                let occupied: BTreeSet<String> = self
                    .doc
                    .objects
                    .iter()
                    .map(|o| o.name.clone())
                    .chain(self.net.line_codes().iter().map(|c| c.name.clone()))
                    .chain(self.net.lines().iter().map(|l| l.name.clone()))
                    .collect();
                let branch_name = unique(format!("_pio_ravens_{name}_impedance"), &occupied);
                let matrix = |positive: f64, zero: f64| -> ConductorMatrix {
                    crate::sequence::calc_phase_from_sequence(
                        phases,
                        positive,
                        zero,
                        crate::sequence::SequenceThird::Divide,
                    )
                };
                self.net.line_codes_mut().push(DistLineCode::new(
                    &branch_name,
                    matrix(r1, r0),
                    matrix(x1, x0),
                ));
                let hot = map[..phases].to_vec();
                self.net.lines_mut().push(DistLine::new(
                    &branch_name,
                    &source_bus,
                    &at.node,
                    hot.clone(),
                    hot,
                    &branch_name,
                    1.0,
                ));
                self.net
                    .buses_mut()
                    .push(DistBus::new(&source_bus, map.clone()));
                if map.len() > phases {
                    self.ground_node(&at.node);
                }
            }
            let mut source = VoltageSource::new(name, source_bus, map, v_magnitude, v_angle);
            source.extras = extras;
            self.net.sources_mut().push(source);
        }
    }

    // ----- transformers -----------------------------------------------------

    #[allow(clippy::too_many_lines)] // one tank maps in one pass: ends, catalog, tests, taps
    fn map_transformers(&mut self) -> Result<()> {
        self.claim(&[
            "PowerTransformer",
            "TransformerTank",
            "TransformerTankEnd",
            "TransformerTankInfo",
            "TransformerEndInfo",
            "ShortCircuitTest",
            "NoLoadTest",
        ]);
        // Each tank is one transformer, the dss modeling convention the
        // upstream converter mirrors (a three-tank PowerTransformer is a
        // bank of one-phase units).
        let mut tanks: Vec<&Obj> = self.doc.of_kind("TransformerTank").collect();
        tanks.sort_by_key(|o| natural_key(&o.name));
        for tank in tanks {
            let inactive_parent = self.doc.of_kind("PowerTransformer").find(|p| {
                fbool(p, "Equipment.inService") == Some(false)
                    && (p.name == tank.name
                        || p.props
                            .get("PowerTransformer.TransformerTank")
                            .and_then(Value::as_array)
                            .is_some_and(|tanks| {
                                tanks.iter().any(|t| {
                                    t.get("IdentifiedObject.name").and_then(Value::as_str)
                                        == Some(tank.name.as_str())
                                })
                            }))
            });
            if let Some(parent) = inactive_parent {
                if !self
                    .net
                    .untyped_objects()
                    .iter()
                    .any(|u| u.class == parent.kind && u.name == parent.name)
                {
                    self.keep_untyped(parent, "equipment is out of service");
                    self.preserve_dependencies(parent);
                }
                continue;
            }
            if self.inactive(tank) {
                continue;
            }
            let name = tank.name.clone();
            let info_name = tank
                .props
                .get("PowerSystemResource.AssetDatasheet")
                .and_then(pointer_name)
                .map(str::to_owned);
            let info = info_name.as_deref().and_then(|n| {
                self.doc
                    .of_kind("TransformerTankInfo")
                    .find(|o| o.name == n)
            });
            let Some(info) = info else {
                self.warn(
                    &C::READ_RAVENS_DIST_RECORD_DROPPED,
                    format!(
                        "transformer tank {name}: no TransformerTankInfo datasheet; the tank has \
                     no voltages or impedances and is kept untyped"
                    ),
                );
                self.keep_unresolved(tank, "missing datasheet");
                continue;
            };

            // Catalog records by end number.
            let end_infos: BTreeMap<u64, &Map<String, Value>> = info
                .props
                .get("TransformerTankInfo.TransformerEndInfos")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|e| {
                            let e = e.as_object()?;
                            let num = e
                                .get("TransformerEndInfo.endNumber")
                                .and_then(Value::as_u64)?;
                            Some((num, e))
                        })
                        .collect()
                })
                .unwrap_or_default();

            let mut ends: Vec<(u64, &Map<String, Value>)> = tank
                .props
                .get("TransformerTank.TransformerTankEnd")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|e| {
                            let e = e.as_object()?;
                            let num = e
                                .get("TransformerEnd.endNumber")
                                .and_then(Value::as_u64)
                                .unwrap_or(1);
                            Some((num, e))
                        })
                        .collect()
                })
                .unwrap_or_default();
            ends.sort_by_key(|(num, _)| *num);
            if ends.len() < 2 {
                self.warn(
                    &C::READ_RAVENS_DIST_RECORD_DROPPED,
                    format!("transformer tank {name}: fewer than two ends; kept untyped"),
                );
                self.keep_unresolved(tank, "fewer than two ends");
                continue;
            }

            validate_transformer_bases(&name, &end_infos)?;

            // Upstream documents also state the terminals once, on the
            // enclosing `PowerTransformer` (the IEEE 13 example's regulator
            // bank and `xfm1`): an end without its own terminal takes the
            // parent's terminal with its end number as sequence number.
            let parent_terminals: Vec<&Map<String, Value>> = self
                .doc
                .of_kind("PowerTransformer")
                .find(|p| {
                    p.name == tank.name
                        || p.props
                            .get("PowerTransformer.TransformerTank")
                            .and_then(Value::as_array)
                            .is_some_and(|tanks| {
                                tanks.iter().any(|t| {
                                    t.get("IdentifiedObject.name").and_then(Value::as_str)
                                        == Some(tank.name.as_str())
                                })
                            })
                })
                .and_then(|p| p.props.get("ConductingEquipment.Terminals"))
                .and_then(Value::as_array)
                .map(|items| items.iter().filter_map(Value::as_object).collect())
                .unwrap_or_default();
            let mut windings = Vec::new();
            let mut clocks = Vec::new();
            let mut phases = 1usize;
            let mut ok = true;
            for (num, end) in &ends {
                let get = |key: &str| end.get(key).and_then(Value::as_f64);
                let node = end
                    .get("ConductingEquipment.Terminals")
                    .and_then(Value::as_array)
                    .and_then(|items| items.first())
                    .and_then(Value::as_object)
                    .or_else(|| {
                        parent_terminals.iter().copied().find(|t| {
                            t.get("ACDCTerminal.sequenceNumber").and_then(Value::as_u64)
                                == Some(*num)
                        })
                    })
                    .and_then(|t| t.get("Terminal.ConnectivityNode"))
                    .and_then(pointer_name)
                    .map(str::to_owned);
                let Some(node) = node else {
                    self.warn(
                        &C::READ_RAVENS_DIST_RECORD_DROPPED,
                        format!("transformer tank {name}: end {num} has no terminal; kept untyped"),
                    );
                    ok = false;
                    break;
                };
                // Both vintages of the phase attribute appear in the wild.
                let letters = end
                    .get("TransformerTankEnd.orderedPhases")
                    .or_else(|| end.get("TransformerTankEnd.phases"))
                    .and_then(Value::as_str)
                    .map(super::expand_phase_code)
                    .unwrap_or_default();
                let Some(einfo) = end_infos.get(num) else {
                    self.warn(
                        &C::READ_RAVENS_DIST_RECORD_DROPPED,
                        format!(
                            "transformer tank {name}: end {num} has no TransformerEndInfo; \
                         kept untyped"
                        ),
                    );
                    ok = false;
                    break;
                };
                let iget = |key: &str| einfo.get(key).and_then(Value::as_f64);
                let conn = einfo
                    .get("TransformerEndInfo.connectionKind")
                    .and_then(Value::as_str)
                    .map_or("Y", kind_suffix);
                let independent = conn == "I";
                let conn =
                    match conn {
                        "D" | "A" => DistWindingConn::Delta,
                        "Y" | "Yn" | "I" => DistWindingConn::Wye,
                        other => {
                            self.warn(&C::READ_RAVENS_DIST_VALUE_SUBSTITUTED, format!(
                            "transformer tank {name}: end {num} connection `{other}` is not \
                             typed; treated as wye"
                        ));
                            DistWindingConn::Wye
                        }
                    };
                // The clock is checked against the winding layout once
                // every end is read.
                clocks.push((
                    *num,
                    einfo.get("TransformerEndInfo.phaseAngleClock").cloned(),
                ));

                let mut map = letters_to_terminals(&letters);
                if map.is_empty() {
                    map = vec!["1".to_owned(), "2".to_owned(), "3".to_owned()];
                    self.defaulted("transformer", &name, "phases");
                }
                let grounded = fbool_map(end, "TransformerEnd.grounded").unwrap_or(false);
                if conn == DistWindingConn::Wye
                    && grounded
                    && !map.iter().any(|t| crate::cim::is_wire_neutral(t))
                {
                    map.push(powerio_core::cim::NEUTRAL_TERMINAL.to_owned());
                }
                let hot = map
                    .iter()
                    .filter(|t| !crate::cim::is_wire_neutral(t))
                    .count();
                // A two-conductor delta or independent end spans one
                // phase-to-phase coil, including a split-phase primary.
                let end_phases = if (independent || conn == DistWindingConn::Delta) && hot == 2 {
                    1
                } else {
                    hot
                };
                phases = phases.max(end_phases);

                let v_ref = iget("TransformerEndInfo.ratedU").unwrap_or(0.0);
                let s_rating = iget("TransformerEndInfo.ratedS").unwrap_or(0.0);
                let mut winding =
                    DistWinding::new(node.clone(), map.clone(), conn, v_ref, s_rating);
                let z_base = crate::electrical::calc_impedance_base(v_ref, s_rating);
                if let (Some(r), Some(z_base)) = (iget("TransformerEndInfo.r"), z_base) {
                    winding.r_pct = r / z_base * 100.0;
                }
                let (rg, xg) = (
                    get("TransformerEnd.rground").unwrap_or(0.0),
                    get("TransformerEnd.xground").unwrap_or(0.0),
                );
                if conn == DistWindingConn::Wye {
                    if grounded {
                        // Solid grounding is the dss default; only a real
                        // impedance needs the explicit neutral fields.
                        if rg.abs() > 0.0 || xg.abs() > 0.0 {
                            winding.r_neutral = Some(rg);
                            winding.x_neutral = Some(xg);
                        }
                        if rg == 0.0
                            && xg == 0.0
                            && map.iter().any(|t| crate::cim::is_wire_neutral(t))
                        {
                            self.ground_node(&node);
                        }
                    } else {
                        // The OpenDSS ungrounded-wye convention: a negative
                        // neutral resistance opens the neutral.
                        winding.r_neutral = Some(-1.0);
                        winding.x_neutral = Some(0.0);
                        self.defaulted("transformer", &name, "rneut");
                    }
                }
                self.use_terminals(&node, &map);
                windings.push(winding);
            }
            if !ok {
                self.keep_unresolved(tank, "incomplete ends");
                continue;
            }
            let leadlag = match clocks_leadlag(&windings, &clocks, phases == 3) {
                Ok(leadlag) => leadlag,
                Err(why) => {
                    self.keep_unresolved(tank, &why);
                    continue;
                }
            };

            // The converter numbers tests in upper-triangular pair order.
            // Require either the grounded-end reference or a name and energised
            // end that agree with this convention before assigning a measurement.
            let pairs = crate::model::pair_keys(windings.len());
            let mut xsc_pct = vec![0.0; pairs.len()];
            let mut seen = BTreeSet::new();
            for (index, (num, _)) in ends.iter().enumerate() {
                let einfo = end_infos[num];
                let Some(tests) = einfo
                    .get("TransformerEndInfo.EnergisedEndShortCircuitTests")
                    .and_then(Value::as_array)
                else {
                    continue;
                };
                for test in tests {
                    let grounded = test.get("ShortCircuitTest.GroundedEnds");
                    let ordinal = test
                        .get("IdentifiedObject.name")
                        .and_then(Value::as_str)
                        .and_then(|name| name.strip_suffix("_shortcircuit"))
                        .and_then(|s| s.rsplit_once('_'))
                        .filter(|(prefix, _)| {
                            *prefix == info.name
                                || einfo
                                    .get("IdentifiedObject.name")
                                    .and_then(Value::as_str)
                                    .and_then(|s| s.rsplit_once('_'))
                                    .is_some_and(|(p, _)| p == *prefix)
                        })
                        .and_then(|(_, s)| s.parse::<usize>().ok())
                        .and_then(|v| v.checked_sub(1));
                    let pair = if let Some(grounded) = grounded {
                        // A test with multiple grounded ends is not a pairwise measurement.
                        let name = match grounded.as_array().map(Vec::as_slice) {
                            Some([end]) => pointer_name(end),
                            None => pointer_name(grounded),
                            _ => None,
                        };
                        name.and_then(|name| {
                            ends.iter().position(|(n, _)| {
                                end_infos[n]
                                    .get("IdentifiedObject.name")
                                    .and_then(Value::as_str)
                                    == Some(name)
                            })
                        })
                        .and_then(|j| {
                            pairs
                                .iter()
                                .position(|pair| *pair == (index.min(j), index.max(j)))
                        })
                    } else if pairs.len() == 1 {
                        Some(0)
                    } else {
                        ordinal.filter(|&k| pairs.get(k).is_some_and(|p| p.0 == index))
                    };
                    let Some(k) = pair.filter(|k| !seen.contains(k)) else {
                        self.warn(&C::READ_RAVENS_DIST_FIELD_UNMAPPED,format!("transformer tank {name}: short-circuit test on end {num} has an ambiguous or duplicate winding pair"));
                        continue;
                    };
                    let Some(z) = test
                        .get("ShortCircuitTest.leakageImpedance")
                        .and_then(Value::as_f64)
                    else {
                        continue;
                    };
                    let base = test
                        .get("TransformerTest.basePower")
                        .and_then(Value::as_f64)
                        .unwrap_or(windings[index].s_rating);
                    if let Some(z_base) =
                        crate::electrical::calc_impedance_base(windings[index].v_ref, base)
                    {
                        let r = super::write::pair_resistance_pct(&windings, pairs[k], base);
                        if z / z_base < r {
                            self.warn(&C::READ_RAVENS_DIST_VALUE_SUBSTITUTED,format!("transformer tank {name}: leakage impedance {z} is below the winding pair resistance; reactance is zero"));
                        }
                        let x = super::write::leakage_reactance_pct(z / z_base, r);
                        xsc_pct[k] = if base.total_cmp(&windings[0].s_rating).is_eq() {
                            x
                        } else {
                            x * (windings[0].s_rating / base)
                        };
                        seen.insert(k);
                    }
                }
            }
            if seen.len() < pairs.len() {
                self.defaulted("transformer", &name, "xhl");
            }

            // The model's mRID is the enclosing `PowerTransformer`'s (matched
            // by name, the upstream convention), not the tank's: the writer
            // regenerates the tank, catalog, and test ids deterministically
            // from the transformer name, and applies the imported id to the
            // `PowerTransformer` object.
            let mut extras = self
                .doc
                .of_kind("PowerTransformer")
                .find(|p| p.name == name)
                .map_or_else(Extras::new, extras_with_mrid);
            // No-load behavior: the dss `%noloadloss` / `%imag` on the
            // winding-1 base, read as distribution CIM reads the same test
            // ([`crate::cim::no_load_test_pct`]: loss in kW, the whole
            // exciting current).
            let s_1 = windings.first().map_or(0.0, |w| w.s_rating);
            for einfo in end_infos.values() {
                let Some(Value::Array(tests)) =
                    einfo.get("TransformerEndInfo.EnergisedEndNoLoadTests")
                else {
                    continue;
                };
                for test in tests {
                    let Some(test) = test.as_object() else {
                        continue;
                    };
                    let number = |key: &str| test.get(key).and_then(Value::as_f64);
                    let Some((loss, imag)) = crate::cim::no_load_test_pct(
                        number("NoLoadTest.loss").unwrap_or(0.0),
                        number("NoLoadTest.excitingCurrent").unwrap_or(0.0),
                        number("TransformerTest.basePower").unwrap_or(s_1),
                        s_1,
                    ) else {
                        continue;
                    };
                    if loss.abs() > 0.0 {
                        extras.insert("%noloadloss".into(), loss.into());
                    }
                    if imag.abs() > 0.0 {
                        extras.insert("%imag".into(), imag.into());
                    }
                }
                break;
            }

            // The end that points at its tap changer is the regulated one
            // (`opendss2xml` writes the pointer on the tap winding).
            let mut retained = Map::new();
            let pointed = ends
                .iter()
                .enumerate()
                .filter_map(|(k, (_, end))| {
                    end.get("TransformerEnd.RatioTapChanger")
                        .and_then(pointer_name)
                        .map(|name| (Some(k), name))
                })
                .collect::<Vec<_>>();
            let controls = if pointed.is_empty() {
                vec![(None, name.as_str())]
            } else {
                pointed
            };
            for (index, rtc_name) in controls {
                let Some(rtc) = self
                    .doc
                    .of_kind("RatioTapChanger")
                    .find(|o| o.name == rtc_name)
                else {
                    if index.is_some() {
                        self.warn(
                            &C::READ_RAVENS_DIST_FIELD_UNMAPPED,
                            format!("transformer tank {name}: missing tap changer {rtc_name}"),
                        );
                    }
                    continue;
                };
                let neutral_u = f_or(rtc, "TapChanger.neutralU", 0.0);
                let k = index
                    .or_else(|| {
                        windings.iter().position(|w| {
                            neutral_u > 0.0 && (w.v_ref - neutral_u).abs() <= 1e-6 * neutral_u.abs()
                        })
                    })
                    .unwrap_or(windings.len() - 1);
                windings[k].tap = super::tap_ratio(&rtc.props);
                retained.insert((k + 1).to_string(), rtc.props.clone().into());
                self.mapped_taps.insert(rtc.name.clone());
            }
            if !retained.is_empty() {
                extras.insert("ravens_tap_changers".into(), retained.into());
            }
            let mut per_winding = Map::new();
            for (key, prop) in [
                ("normhkva", "TransformerEndInfo.shortTermS"),
                ("emerghkva", "TransformerEndInfo.emergencyS"),
            ] {
                let values: Vec<_> = ends
                    .iter()
                    .map(|(n, _)| end_infos[n].get(prop).and_then(Value::as_f64))
                    .collect();
                if let Some(primary) = values[0] {
                    extras.insert(key.into(), (primary / 1e3).into());
                }
                let proportional =
                    values
                        .iter()
                        .zip(&windings)
                        .all(|(&actual, w)| match (actual, values[0]) {
                            (None, None) => true,
                            (Some(value), Some(primary)) if windings[0].s_rating > 0.0 => {
                                (value - primary * (w.s_rating / windings[0].s_rating)).abs()
                                    <= 1e-13 * value.abs()
                            }
                            _ => false,
                        });
                if !proportional {
                    per_winding.insert(key.into(), serde_json::json!(values));
                }
            }
            if !per_winding.is_empty() {
                extras.insert("ravens_winding_ratings".into(), per_winding.into());
            }
            let mut transformer = DistTransformer::new(name, windings, xsc_pct, phases.max(1));
            transformer.extras = extras;
            if let Some(convention) = leadlag {
                transformer
                    .extras
                    .insert("leadlag".into(), convention.into());
            }
            self.net.transformers_mut().push(transformer);
        }
        Ok(())
    }

    // ----- buses ------------------------------------------------------------

    fn finish_buses(&mut self) {
        self.claim(&["Location", "PositionPoint"]);
        let mut locations: BTreeMap<String, crate::geo::DistLocation> = BTreeMap::new();
        for obj in self.doc.of_kind("Location") {
            let Some(node) = obj.name.strip_suffix("_Location") else {
                continue;
            };
            let point = obj
                .props
                .get("Location.PositionPoints")
                .and_then(Value::as_array)
                .and_then(|items| items.first())
                .and_then(Value::as_object);
            let coord = |key: &str| {
                point.and_then(|p| p.get(key)).and_then(|v| {
                    v.as_f64()
                        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                })
            };
            if let (Some(x), Some(y)) = (
                coord("PositionPoint.xPosition"),
                coord("PositionPoint.yPosition"),
            ) {
                locations.insert(
                    node.to_owned(),
                    crate::geo::DistLocation { x, y, kind: None },
                );
            }
        }

        for obj in self.doc.sorted_of_kind("ConnectivityNode") {
            let terminals: Vec<String> = self
                .node_terminals
                .get(&obj.name)
                .map(|set| set.iter().map(u8::to_string).collect())
                .unwrap_or_default();
            if terminals.is_empty() {
                self.keep_untyped(obj, "no active equipment states any conductor at this node");
                continue;
            }
            let mut bus = DistBus::new(obj.name.clone(), terminals);
            bus.grounded = self.grounded_terminals(&obj.name);
            if let Some(set) = obj
                .props
                .get("ConnectivityNode.OperationalLimitSet")
                .and_then(pointer_name)
            {
                let limits = limit_set(self.doc, set);
                // opendss2xml states these limits on sqrt(3) * Bus.kVBase,
                // including single-phase equipment. Typed scalar bounds are
                // phase-to-ground volts, like PMD's vm_lb/vm_ub.
                bus.v_min = limits.v_low.map(crate::electrical::calc_wye_phase_voltage);
                bus.v_max = limits.v_high.map(crate::electrical::calc_wye_phase_voltage);
            }
            bus.location = locations.remove(&obj.name);
            bus.extras = extras_with_mrid(obj);
            self.net.buses_mut().push(bus);
        }

        // Terminals seen on nodes the document never declared.
        let declared: BTreeSet<&String> = self.net.buses().iter().map(|b| &b.id).collect();
        let missing: Vec<String> = self
            .node_terminals
            .keys()
            .filter(|n| !declared.contains(n))
            .cloned()
            .collect();
        for node in missing {
            self.warn(
                &C::READ_RAVENS_DIST_VALUE_DEFAULTED,
                format!("terminal points at undeclared ConnectivityNode `{node}`; bus created"),
            );
            let terminals: Vec<String> = self.node_terminals[&node]
                .iter()
                .map(u8::to_string)
                .collect();
            let mut bus = DistBus::new(node.clone(), terminals);
            bus.grounded = self.grounded_terminals(&node);
            self.net.buses_mut().push(bus);
        }
    }

    /// The grounded terminals of a node. A document with `Ground` objects
    /// states grounding explicitly and they are the whole answer; one
    /// without (the upstream converters write none) grounds the neutral of
    /// every node a grounded wye end, load, or bank implies.
    fn grounded_terminals(&self, node: &str) -> Vec<String> {
        if self.node_grounds.is_empty() {
            return if self.node_grounded.contains(node) {
                vec![powerio_core::cim::NEUTRAL_TERMINAL.to_owned()]
            } else {
                Vec::new()
            };
        }
        self.node_grounds.get(node).cloned().unwrap_or_default()
    }

    // ----- grounds -----------------------------------------------------------

    /// A `Ground` grounds the conductors its terminal's phase code names at
    /// its node; a code naming none grounds the neutral.
    fn map_grounds(&mut self) {
        self.claim(&["Ground"]);
        for obj in self.doc.sorted_of_kind("Ground") {
            if self.inactive(obj) {
                continue;
            }
            let terminals = terminal_entries(&obj.props);
            let Some(at) = terminals.first() else {
                self.keep_untyped(obj, "no terminal");
                continue;
            };
            let mut grounded = letters_to_terminals(&at.phases);
            if grounded.is_empty() {
                grounded.push(powerio_core::cim::NEUTRAL_TERMINAL.to_owned());
                self.defaulted("ground", &obj.name, "phases");
            }
            self.use_terminals(&at.node, &grounded);
            let entry = self.node_grounds.entry(at.node.clone()).or_default();
            for t in grounded {
                if !entry.contains(&t) {
                    entry.push(t);
                }
            }
        }
    }

    // ----- untyped preservation ----------------------------------------------

    fn keep_untyped(&mut self, obj: &Obj, why: &str) {
        self.warn(
            &C::READ_RAVENS_DIST_RETAINED_SOURCE_ONLY,
            format!(
                "{} {}: {why}; preserved untyped (round-trips to MG-RAVENS, dropped elsewhere)",
                obj.kind, obj.name
            ),
        );
        self.push_untyped(obj);
    }

    /// Keep in-service equipment the reader cannot type, marked so the
    /// readiness audit refuses canonical conversion
    /// ([`crate::readiness::UNRESOLVED_RAVENS_KEY`]): dropping a line
    /// segment, switch, transformer or load the source states in service
    /// would disconnect or change the circuit.
    fn keep_unresolved(&mut self, obj: &Obj, why: &str) {
        self.warn(
            &C::READ_RAVENS_DIST_RETAINED_SOURCE_ONLY,
            format!(
                "{} {}: {why}; preserved untyped (round-trips to MG-RAVENS; refused by \
                 conversion to other formats)",
                obj.kind, obj.name
            ),
        );
        self.push_untyped(obj);
        if let Some(object) = self.net.untyped_objects_mut().last_mut() {
            object.props.push((
                Some(crate::readiness::UNRESOLVED_RAVENS_KEY.into()),
                why.to_owned(),
            ));
        }
    }

    fn push_untyped(&mut self, obj: &Obj) {
        let raw = serde_json::to_string(&obj.props).expect("a JSON object is serializable");
        self.net.untyped_objects_mut().push(UntypedObject::new(
            obj.kind.clone(),
            obj.name.clone(),
            vec![
                (Some("ravens_path".into()), obj.path.join("/")),
                (Some("ravens_json".into()), raw),
            ],
        ));
    }

    /// Kinds with no typed mapping are preserved per object (with their root
    /// path, so the writer re-nests them exactly), and reported per kind.
    fn preserve_unclaimed(&mut self) {
        let mut by_kind: BTreeMap<String, usize> = BTreeMap::new();
        let unclaimed: Vec<usize> = self
            .doc
            .objects
            .iter()
            .enumerate()
            .filter(|(_, o)| {
                !(o.nested
                    || self.consumed.contains(o.kind.as_str())
                    || o.kind == "RatioTapChanger" && self.mapped_taps.contains(&o.name))
            })
            .map(|(i, _)| i)
            .collect();
        let mut retained: BTreeSet<_> = self
            .net
            .untyped_objects()
            .iter()
            .map(|u| (u.class.clone(), u.name.clone()))
            .collect();
        for i in unclaimed {
            let obj = &self.doc.objects[i];
            if !retained.insert((obj.kind.clone(), obj.name.clone())) {
                continue;
            }
            self.push_untyped(obj);
            if obj.kind != "EnergyConsumerSchedule"
                || self
                    .net
                    .untyped_objects()
                    .last()
                    .and_then(UntypedObject::regular_load_shape)
                    .is_none()
            {
                *by_kind.entry(obj.kind.clone()).or_default() += 1;
            }
        }
        for (kind, count) in by_kind {
            self.warn(
                &C::READ_RAVENS_DIST_CLASS_UNMAPPED,
                format!(
                    "{count} {kind} object(s) have no typed model; preserved untyped \
                 (round-trips to MG-RAVENS, dropped elsewhere)"
                ),
            );
        }
    }
}

/// The `leadlag` convention a tank's stated `phaseAngleClock`s need, or why
/// they cannot be read: the model expresses a vector group by its winding
/// connections and the delta orientation, so each stated clock must be one
/// the winding layout represents under OpenDSS's default convention (a
/// delta–wye pair is clock 1) or, for every end alike, under the European
/// one (clock 11, `leadlag` `euro`) ([`crate::cim::clocks_leadlag`]). An
/// absent clock takes the represented one.
fn clocks_leadlag(
    windings: &[DistWinding],
    clocks: &[(u64, Option<Value>)],
    three_phase: bool,
) -> std::result::Result<Option<&'static str>, String> {
    let mut stated = Vec::with_capacity(clocks.len());
    for (num, clock) in clocks {
        stated.push(match clock {
            None => None,
            Some(value) => match value.as_f64() {
                Some(clock) if clock.fract() == 0.0 && (0.0..12.0).contains(&clock) => Some(clock),
                _ => {
                    return Err(format!(
                        "end {num} phaseAngleClock {value} is not a clock number"
                    ));
                }
            },
        });
    }
    crate::cim::clocks_leadlag(windings, &stated, three_phase).map_err(|m| {
        let num = clocks
            .get(m.winding)
            .map_or(m.winding as u64 + 1, |(num, _)| *num);
        format!(
            "end {num} phaseAngleClock {} is not represented by its winding layout \
             (clock {}, or its European counterpart); the model has no other vector-group shift",
            m.stated, m.represented
        )
    })
}

fn fbool_map(map: &Map<String, Value>, key: &str) -> Option<bool> {
    map.get(key).and_then(Value::as_bool)
}

/// A fresh extras map carrying the object's imported mRID under
/// [`MRID_KEY`], so a RAVENS round trip reuses the source id.
fn extras_with_mrid(obj: &Obj) -> Extras {
    let mut extras = Extras::new();
    if let Some(id) = mrid(obj) {
        extras.insert(MRID_KEY.into(), id.into());
    }
    extras
}

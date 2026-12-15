//! Fixed-interval, dimensionless P/Q multipliers shared by the distribution formats.
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

use serde_json::{Value, json};

use crate::{DistTargetFormat, MulticonductorNetwork, UntypedObject};

/// Active and reactive multipliers in OpenDSS order. The first sample is at
/// one interval, and the final sample applies at time zero on a repeating axis.
#[derive(Clone, Debug, PartialEq)]
pub struct RegularLoadShape {
    pub interval_seconds: f64,
    pub p: Vec<f64>,
    pub q: Vec<f64>,
}

impl UntypedObject {
    /// Interpret a literal OpenDSS load shape or native RAVENS schedule.
    /// File-backed, absolute-power, and irregular profiles retain their original representation.
    #[must_use]
    pub fn regular_load_shape(&self) -> Option<RegularLoadShape> {
        if self.class.eq_ignore_ascii_case("loadshape") {
            let mut step = 3600.0;
            let mut npts = None;
            let mut p = None;
            let mut q = None;
            for (key, value) in &self.props {
                let key = key.as_deref()?.to_ascii_lowercase();
                let value = value.trim();
                match key.as_str() {
                    "npts" => npts = Some(value.parse::<usize>().ok()?),
                    "interval" | "minterval" | "sinterval" => {
                        step = value.parse::<f64>().ok()?
                            * match key.as_str() {
                                "interval" => 3600.0,
                                "minterval" => 60.0,
                                _ => 1.0,
                            };
                    }
                    "pmult" | "mult" | "qmult" => {
                        let values = value
                            .trim_matches(['(', ')', '[', ']'])
                            .split(|c: char| c.is_whitespace() || c == ',')
                            .filter(|v| !v.is_empty())
                            .map(str::parse::<f64>)
                            .collect::<Result<Vec<_>, _>>()
                            .ok()?;
                        if key == "qmult" {
                            q = Some(values);
                        } else {
                            p = Some(values);
                        }
                    }
                    "useactual"
                        if ["false", "no", "n", "0"]
                            .contains(&value.to_ascii_lowercase().as_str()) => {}
                    _ => return None,
                }
            }
            let p = p?;
            if npts.is_some_and(|n| n != p.len()) {
                return None;
            }
            let q = q.unwrap_or_else(|| p.clone());
            return RegularLoadShape::new(step, p, q);
        }
        if self.class != "EnergyConsumerSchedule" {
            return None;
        }
        let raw = self
            .props
            .iter()
            .find(|(k, _)| k.as_deref() == Some("ravens_json"))?;
        let obj: Value = serde_json::from_str(&raw.1).ok()?;
        for (key, v) in obj.as_object()? {
            if key.starts_with("IdentifiedObject.") || key == "Ravens.cimObjectType" {
                continue;
            }
            match key.as_str() {
                "BasicIntervalSchedule.value1Unit" | "BasicIntervalSchedule.value2Unit"
                    if v.as_str() == Some("UnitSymbol.none") => {}
                "BasicIntervalSchedule.value1Multiplier"
                | "BasicIntervalSchedule.value2Multiplier"
                    if v.as_str() == Some("UnitMultiplier.none") => {}
                "EnergyConsumerSchedule.timeStep" | "EnergyConsumerSchedule.RegularTimePoints" => {}
                _ => return None,
            }
        }
        let step = obj.get("EnergyConsumerSchedule.timeStep")?.as_f64()?;
        let mut values = BTreeMap::new();
        for row in obj
            .get("EnergyConsumerSchedule.RegularTimePoints")?
            .as_array()?
        {
            let n = row.get("RegularTimePoint.sequenceNumber")?.as_u64()?;
            let p = row.get("RegularTimePoint.value1")?.as_f64()?;
            let q = row.get("RegularTimePoint.value2")?.as_f64()?;
            if values.insert(n, (p, q)).is_some() {
                return None;
            }
        }
        if !values.keys().copied().eq(1..=values.len() as u64) {
            return None;
        }
        let (p, q) = values.into_values().unzip();
        RegularLoadShape::new(step, p, q)
    }
}

impl RegularLoadShape {
    fn new(interval_seconds: f64, p: Vec<f64>, q: Vec<f64>) -> Option<Self> {
        (interval_seconds.is_finite()
            && interval_seconds > 0.0
            && !p.is_empty()
            && p.len() == q.len()
            && p.iter().chain(&q).all(|v| v.is_finite()))
        .then_some(Self {
            interval_seconds,
            p,
            q,
        })
    }
    fn schedule(&self, name: &str) -> UntypedObject {
        let points: Vec<_> = self
            .p
            .iter()
            .zip(&self.q)
            .enumerate()
            .map(|(k, (p, q))| {
                json!({
                    "Ravens.cimObjectType":"RegularTimePoint","RegularTimePoint.sequenceNumber":k+1,
                    "RegularTimePoint.value1":p,"RegularTimePoint.value2":q
                })
            })
            .collect();
        let data = json!({"Ravens.cimObjectType":"EnergyConsumerSchedule","IdentifiedObject.name":name,
            "IdentifiedObject.mRID":crate::ravens::det_mrid("EnergyConsumerSchedule",name),
            "BasicIntervalSchedule.value1Unit":"UnitSymbol.none","BasicIntervalSchedule.value2Unit":"UnitSymbol.none",
            "EnergyConsumerSchedule.timeStep":self.interval_seconds,"EnergyConsumerSchedule.RegularTimePoints":points});
        UntypedObject::new(
            "EnergyConsumerSchedule",
            name,
            vec![
                (Some("ravens_path".into()), "BasicIntervalSchedule".into()),
                (Some("ravens_json".into()), data.to_string()),
            ],
        )
    }
}

fn native_series(name: &str, step: f64, values: &[f64]) -> UntypedObject {
    let time: Vec<_> = (1..=values.len()).map(|i| step * i as f64).collect();
    UntypedObject::new(
        "time_series",
        name,
        vec![(None, json!({"time":time,"values":values}).to_string())],
    )
}

fn named_axis(object: &UntypedObject) -> Option<(Vec<f64>, Vec<f64>)> {
    let [(None, raw)] = object.props.as_slice() else {
        return None;
    };
    let doc: Value = serde_json::from_str(raw).ok()?;
    numeric_axis(&doc)
}

fn numeric_axis(doc: &Value) -> Option<(Vec<f64>, Vec<f64>)> {
    if doc
        .as_object()?
        .keys()
        .any(|k| !matches!(k.as_str(), "values" | "time" | "description"))
    {
        return None;
    }
    let array = |key: &str| {
        doc.get(key)?
            .as_array()?
            .iter()
            .map(Value::as_f64)
            .collect::<Option<Vec<_>>>()
    };
    Some((array("time")?, array("values")?))
}

pub(crate) fn representable_bmopf_series(value: &Value) -> bool {
    numeric_axis(value).is_some_and(|(time, values)| {
        time.len() == values.len()
            && values.iter().all(|v| v.is_finite())
            && regular_interval(&time).is_some()
    })
}

fn regular_interval(time: &[f64]) -> Option<f64> {
    let first = *time.first()?;
    let dt = if first == 0.0 { *time.get(1)? } else { first };
    if time
        .iter()
        .enumerate()
        .any(|(i, &t)| (t - (first + i as f64 * dt)).abs() > 1e-9 * dt.abs())
    {
        return None;
    }
    (dt.is_finite() && dt > 0.0).then_some(dt)
}

fn from_axes(p: Option<&UntypedObject>, q: Option<&UntypedObject>) -> Option<RegularLoadShape> {
    let (time, values) = named_axis(p.or(q)?)?;
    let (mut p, mut q) = match (p, q) {
        (Some(_), Some(other)) => {
            let (qt, q) = named_axis(other)?;
            if time != qt {
                return None;
            }
            (values, q)
        }
        (Some(_), None) => (values, vec![1.0; time.len()]),
        (None, Some(_)) => (vec![1.0; time.len()], values),
        (None, None) => return None,
    };
    if p.len() != time.len() || q.len() != time.len() {
        return None;
    }
    let dt = regular_interval(&time)?;
    if time[0] == 0.0 {
        p.rotate_left(1);
        q.rotate_left(1);
    }
    RegularLoadShape::new(dt, p, q)
}

fn from_bmopf<'a>(
    net: &'a MulticonductorNetwork,
    held: &mut Cow<'a, MulticonductorNetwork>,
    notes: &mut Vec<String>,
) {
    let objects = net.untyped_objects();
    let profiles: BTreeMap<_, _> = objects
        .iter()
        .filter(|u| u.class == "time_series")
        .map(|u| (u.name.as_str(), u))
        .collect();
    let mut occupied: BTreeSet<_> = objects
        .iter()
        .map(|u| u.name.to_ascii_lowercase())
        .collect();
    let mut generated = BTreeMap::new();
    let mut consumed = BTreeSet::new();
    for (index, load) in net.loads().iter().enumerate() {
        let Some(refs) = load.extras.get("time_series").and_then(Value::as_object) else {
            continue;
        };
        if refs.is_empty()
            || refs
                .keys()
                .any(|k| !matches!(k.as_str(), "p_nom" | "q_nom"))
        {
            continue;
        }
        let p = refs.get("p_nom").and_then(Value::as_str);
        let q = refs.get("q_nom").and_then(Value::as_str);
        if refs.len() != usize::from(p.is_some()) + usize::from(q.is_some())
            || [p, q]
                .into_iter()
                .flatten()
                .any(|id| !profiles.contains_key(id))
        {
            continue;
        }
        let name = match generated.entry((p, q)) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let Some(shape) = from_axes(
                    p.and_then(|id| profiles.get(id).copied()),
                    q.and_then(|id| profiles.get(id).copied()),
                ) else {
                    continue;
                };
                let mut name = format!("{}_shape", load.name);
                while !occupied.insert(name.to_ascii_lowercase()) {
                    name.push('_');
                }
                held.to_mut()
                    .untyped_objects_mut()
                    .push(shape.schedule(&name));
                entry.insert(name)
            }
        };
        let extra = &mut held.to_mut().loads_mut()[index].extras;
        extra.remove("time_series");
        extra.insert("daily".into(), name.as_str().into());
        consumed.extend([p, q].into_iter().flatten());
    }
    if !consumed.is_empty() {
        // A second load may still reference a profile on an incompatible axis.
        for l in held.loads() {
            if let Some(refs) = l.extras.get("time_series").and_then(Value::as_object) {
                for name in refs.values().filter_map(Value::as_str) {
                    consumed.remove(name);
                }
            }
        }
        held.to_mut()
            .untyped_objects_mut()
            .retain(|u| u.class != "time_series" || !consumed.contains(u.name.as_str()));
        notes.push("finite BMOPF profiles are represented by repeating load shapes beyond their stated time horizon".into());
    }
}

fn profile_tables<'a>(
    net: &'a MulticonductorNetwork,
    target: DistTargetFormat,
    held: &mut Cow<'a, MulticonductorNetwork>,
) -> BTreeMap<String, (String, String)> {
    let objects = net.untyped_objects();
    let mut claimed = BTreeSet::new();
    let mut duplicates = BTreeSet::new();
    for u in objects.iter().filter(|u| {
        u.class.eq_ignore_ascii_case("loadshape") || u.class == "EnergyConsumerSchedule"
    }) {
        let name = u.name.to_ascii_lowercase();
        if !claimed.insert(name.clone()) {
            duplicates.insert(name);
        }
    }
    let mut used: BTreeSet<_> = objects
        .iter()
        .filter(|u| u.class == "time_series")
        .map(|u| u.name.clone())
        .collect();
    let mut references = BTreeMap::new();
    for (idx, obj) in objects.iter().enumerate() {
        if duplicates.contains(&obj.name.to_ascii_lowercase()) {
            continue;
        }
        if target == DistTargetFormat::RavensJson && obj.class == "EnergyConsumerSchedule" {
            references.insert(
                obj.name.to_ascii_lowercase(),
                (obj.name.clone(), obj.name.clone()),
            );
            continue;
        }
        let Some(shape) = obj.regular_load_shape() else {
            continue;
        };
        if target == DistTargetFormat::RavensJson {
            held.to_mut().untyped_objects_mut()[idx] = shape.schedule(&obj.name);
            references.insert(
                obj.name.to_ascii_lowercase(),
                (obj.name.clone(), obj.name.clone()),
            );
        } else {
            if !(shape.interval_seconds * shape.p.len() as f64).is_finite() {
                continue;
            }
            let mut free = |base: String| {
                let mut n = base;
                while !used.insert(n.clone()) {
                    n.push('_');
                }
                n
            };
            let p = free(obj.name.clone());
            let q = if shape.p == shape.q {
                p.clone()
            } else {
                free(format!("{}_q", obj.name))
            };
            held.to_mut().untyped_objects_mut()[idx] =
                native_series(&p, shape.interval_seconds, &shape.p);
            if p != q {
                held.to_mut().untyped_objects_mut().push(native_series(
                    &q,
                    shape.interval_seconds,
                    &shape.q,
                ));
            }
            references.insert(obj.name.to_ascii_lowercase(), (p, q));
        }
    }
    references
}

/// Materialize profile tables in the target vocabulary. Existing source
/// objects remain available on the network passed by the caller.
pub(crate) fn for_target(
    net: &MulticonductorNetwork,
    target: DistTargetFormat,
) -> (Cow<'_, MulticonductorNetwork>, Vec<String>) {
    let mut held = Cow::Borrowed(net);
    let mut notes = Vec::new();
    if !matches!(
        target,
        DistTargetFormat::Dss | DistTargetFormat::RavensJson | DistTargetFormat::BmopfJson
    ) {
        return (held, notes);
    }
    if target != DistTargetFormat::Dss {
        let references = profile_tables(net, target, &mut held);
        let modes = ["daily", "yearly", "duty"];
        let mut periodic = false;
        for (idx, load) in net.loads().iter().enumerate() {
            if target == DistTargetFormat::RavensJson {
                for key in modes {
                    if let Some(name) = load.extras.get(key).and_then(Value::as_str)
                        && let Some((canonical, _)) = references.get(&name.to_ascii_lowercase())
                        && name != canonical
                    {
                        held.to_mut().loads_mut()[idx]
                            .extras
                            .insert(key.into(), canonical.as_str().into());
                    }
                }
                continue;
            }
            if load.extras.contains_key("time_series") {
                continue;
            }
            let mut modes_present = modes.iter().filter_map(|key| load.extras.get(*key));
            let Some(first) = modes_present.next().and_then(Value::as_str) else {
                continue;
            };
            if modes_present.any(|v| {
                v.as_str()
                    .is_none_or(|name| !name.eq_ignore_ascii_case(first))
            }) {
                continue;
            }
            let Some((p, q)) = references.get(&first.to_ascii_lowercase()) else {
                continue;
            };
            let extras = &mut held.to_mut().loads_mut()[idx].extras;
            for key in modes {
                extras.remove(key);
            }
            extras.insert("time_series".into(), json!({"p_nom":p,"q_nom":q}));
            periodic = true;
        }
        if periodic {
            notes.push("BMOPF records one cycle of the load shape; repetition beyond its last sample is not specified".into());
        }
    }
    // Converting native time series removes consumed rows. Do that after all
    // in-place replacements indexed by the original object table.
    if target != DistTargetFormat::BmopfJson
        && *net.source_format() == Some(crate::DistSourceFormat::BmopfJson)
    {
        from_bmopf(net, &mut held, &mut notes);
    }
    (held, notes)
}

//! Migrate the fields shared with an HDF5 companion before rendering JSON.
//! The transport owns the file and arrays. The electrical writer owns the
//! component identities and device bases used by their associations.
use super::{
    BTreeMap, BalancedNetwork, Diagnostics, Result, TextEmission, Value, error, integer, version,
};
use crate::format::{self, TargetFormat};
use std::borrow::Cow;

const FILE: &str = "time_series_storage_file";
const ASSOCIATIONS: &str = "time_series_associations";

fn associations(doc: &Value) -> Result<&[Value]> {
    match doc.get(ASSOCIATIONS) {
        None => Ok(&[]),
        Some(Value::Array(rows)) => Ok(rows),
        _ => Err(error("Sienna time_series_associations must be an array")),
    }
}

pub fn companion(doc: &Value) -> Result<Option<&str>> {
    match doc.get(FILE) {
        None | Some(Value::Null) if associations(doc)?.is_empty() => Ok(None),
        None | Some(Value::Null) => {
            Err(error("Sienna time-series associations require a companion"))
        }
        Some(Value::String(name)) if !name.is_empty() => Ok(Some(name)),
        _ => Err(error("Sienna companion must be a single relative filename")),
    }
}

fn timestamp(row: &Value, modern: bool) -> Result<Option<String>> {
    let Some(time) = row["initial_timestamp"].as_str() else {
        return Ok(None);
    };
    if row["time_reference"] != "zoneless" {
        return Ok(None);
    }
    // InfraStore's older schemas spell the same local clock with a Z.
    let local = time
        .strip_suffix('Z')
        .or_else(|| time.strip_suffix("+00:00"))
        .unwrap_or(time);
    if local.get(10..).is_some_and(|s| s.contains(['+', '-'])) {
        return Err(error(
            "A zoneless Sienna timestamp cannot declare a nonzero UTC offset",
        ));
    }
    Ok(if modern {
        (time != local).then(|| local.to_owned())
    } else {
        (!time.ends_with('Z')).then(|| format!("{local}Z"))
    })
}

fn migrate(doc: &mut Cow<'_, Value>, source: &Value, cross_version: bool) -> Result<()> {
    if cross_version {
        doc.to_mut()[FILE] = source[FILE].clone();
        doc.to_mut()[ASSOCIATIONS] = Value::Array(associations(source)?.to_vec());
    }
    let rows = associations(doc)?;
    if rows.is_empty() {
        return Ok(());
    }
    // Index only referenced owners. No component or association scan per row.
    let mut owners: BTreeMap<String, BTreeMap<i64, bool>> = BTreeMap::new();
    for row in rows {
        if cross_version && row["owner_category"] != "Component" {
            return Err(error(
                "Cross-version Sienna time series require an owner retained in the target electrical document",
            ));
        }
        let per_unit = row["unit_system"] == "COMPONENT_BASE";
        if cross_version || per_unit {
            let kind = row["owner_type"]
                .as_str()
                .ok_or_else(|| error("missing Sienna time-series owner type"))?;
            *owners
                .entry(kind.to_owned())
                .or_default()
                .entry(integer(row, "owner_id")?)
                .or_default() |= per_unit;
        }
    }
    for (kind, mut requested) in owners {
        let mut bases = BTreeMap::new();
        if requested.values().any(|&v| v) {
            for row in super::rows(source, &kind)? {
                if let Some(id) = row["id"].as_i64()
                    && requested.contains_key(&id)
                {
                    bases.insert(id, &row["base_power"]);
                }
            }
        }
        if matches!(doc, Cow::Borrowed(_)) {
            if bases.len() != requested.len() {
                return Err(error(
                    "Per-unit Sienna time series require a retained component owner",
                ));
            }
            continue;
        }
        if let Some(target) = doc.to_mut()["components"]
            .get_mut(&kind)
            .and_then(Value::as_array_mut)
        {
            for row in target {
                let Some(id) = row["id"].as_i64() else {
                    continue;
                };
                if requested.remove(&id) != Some(true) {
                    continue;
                }
                let base = *bases.get(&id).ok_or_else(|| {
                    error("Per-unit Sienna time series require a retained component owner")
                })?;
                if base.as_f64() != row["base_power"].as_f64() {
                    if matches!(
                        kind.as_str(),
                        "PowerLoad" | "InterruptiblePowerLoad" | "StandardLoad" | "ExponentialLoad"
                    ) && row["power_units"] == "NATURAL_UNITS"
                        && base.as_f64().is_some()
                    {
                        row["base_power"] = base.clone();
                    } else {
                        return Err(error(
                            "Changed Sienna component base requires rebasing its companion arrays before emission",
                        ));
                    }
                }
            }
        }
        if !requested.is_empty() {
            return Err(error(
                "Sienna time series require an owner retained in the target electrical document",
            ));
        }
    }
    Ok(())
}

pub fn emit(
    net: &BalancedNetwork,
    original: &Value,
    source: Option<&powerio_core::Source>,
    target: TargetFormat,
) -> Result<(Vec<u8>, Vec<powerio_core::Diagnostic>)> {
    let TargetFormat::SiennaJson { version: requested } = target else {
        return Err(error("expected a Sienna JSON target"));
    };
    let old = version(original)?;
    let selected = if requested == 0 { old } else { requested };
    let replay = source.filter(|s| {
        selected == old
            && s.format()
                .and_then(|f| format::parse_target_format(f.as_str()))
                .is_some_and(|f| matches!(f, TargetFormat::SiennaJson { .. }))
    });
    let mut diagnostics = Vec::new();
    let mut doc = if replay.is_some() {
        Cow::Borrowed(original)
    } else {
        format::check_acdc_target(net, target)?;
        let working = net.physical_for_emission()?;
        let mut projection = Diagnostics::new();
        let projected = format::project_fields(&working, target, &mut projection);
        let physical = projected.as_ref().unwrap_or(&working);
        let (doc, warnings) =
            super::write_document(physical, selected, Some(original), false, None)?;
        let mut result = TextEmission::new(String::new(), warnings);
        result.diagnostics.extend(projection.into_records());
        format::append_emit_warnings(physical, target, &mut result);
        format::warn_normalized_tap(net, target, &mut result);
        diagnostics = result.diagnostics;
        Cow::Owned(doc)
    };
    migrate(&mut doc, original, selected != old)?;
    // A retained overlay holds the associations and owner bases but is
    // not an electrical document. Replay the actual source, parsing it only
    // when a timestamp has to change even within the same schema version.
    let mut replay = replay
        .map(powerio_core::Source::primary_buffer)
        .transpose()
        .map_err(|e| error(e.to_string()))?;
    for index in 0..associations(&doc)?.len() {
        if let Some(time) = timestamp(&doc[ASSOCIATIONS][index], selected == 4)? {
            if let Some(buffer) = replay.take() {
                let full = serde_json::from_slice(buffer.content_bytes())
                    .map_err(|e| error(e.to_string()))?;
                if associations(&full)? != associations(&doc)? {
                    return Err(error(
                        "Sienna time-series associations differ from the source",
                    ));
                }
                doc = Cow::Owned(full);
            }
            doc.to_mut()[ASSOCIATIONS][index]["initial_timestamp"] = Value::String(time);
        }
    }
    if let Some(buffer) = replay {
        return Ok((buffer.bytes().to_vec(), diagnostics));
    }
    let mut bytes = serde_json::to_vec_pretty(&*doc).map_err(|e| error(e.to_string()))?;
    bytes.push(b'\n');
    Ok((bytes, diagnostics))
}

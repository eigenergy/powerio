use super::{
    BTreeMap, BTreeSet, Diagnostics, ELECTRICAL_KINDS, Result, Value, codes, json, power_scale,
};

// Power-family fields that can remain outside the balanced value. Their units
// follow the enclosing component, including nested MinMax and ramp-rate pairs.
const POWER_FIELDS: &[&str] = &[
    "ramp_limits",
    "power_trajectory",
    "standing_loss",
    "operational_flow_limit",
    "rating_from",
    "rating_to",
    "peak_active_power",
    "peak_reactive_power",
    "active_power_flow",
    "reactive_power_flow",
];
const REFERENCES: &[&str] = &[
    "bus",
    "arc",
    "area",
    "load_zone",
    "from_id",
    "to_id",
    "circuit",
    "star_bus",
    "primary_circuit",
    "secondary_circuit",
    "tertiary_circuit",
    "dynamic_injector",
    "entity_id",
    "owner_id",
    "component_id",
    "service_id",
    "plant_id",
    "control_id",
    "attribute_id",
    "trading_hub_id",
];

fn scale(value: &mut Value, factor: f64) {
    match value {
        Value::Number(n) => {
            if let Some(v) = n.as_f64() {
                *value = json!(v * factor);
            }
        }
        Value::Object(o) => {
            for v in o.values_mut() {
                scale(v, factor);
            }
        }
        Value::Array(a) => {
            for v in a {
                scale(v, factor);
            }
        }
        _ => {}
    }
}

/// An omitted optional field can clear an old setting. Never copy its
/// previous value back into the row, even if the new value is unbounded.
fn generated_optional(kind: &str, key: &str) -> bool {
    match key {
        "rating_b" | "rating_c" => matches!(kind, "Line" | "TransformerCircuit"),
        "control_objective"
        | "control_limits"
        | "controlled_quantity_limits"
        | "tap_ratio_limits"
        | "phase_angle_limits"
        | "controlled_voltage_limits"
        | "controlled_active_power_flow_limits"
        | "controlled_reactive_power_flow_limits"
        | "regulated_bus_number"
        | "number_of_tap_positions" => kind == "TransformerCircuit",
        _ => false,
    }
}

fn retain_fields(kind: &str, row: &mut Value, previous: &Value) -> Result<()> {
    let factor = if previous.get("power_units").is_some() && row.get("power_units").is_some() {
        Some(power_scale(previous)? / power_scale(row)?)
    } else {
        None
    };
    let fields = row.as_object_mut().expect("generated component");
    let owner = super::retention::Kind::of(kind);
    // A retained row matched by numeric id is necessarily an object.
    let previous = previous.as_object().expect("component with id");
    for (key, value) in previous {
        if owner.regenerated().contains(&key.as_str()) || key == "reactive_power_limits" {
            // Only the schema endpoints of a pair belong to the writer.
            if let (Some(source), Some(pair)) = (
                value.as_object(),
                fields.get_mut(key).and_then(Value::as_object_mut),
            ) {
                for (field, extra) in source {
                    if !pair.contains_key(field) {
                        pair.insert(field.clone(), extra.clone());
                    }
                }
            }
            continue;
        }
        let maximum = owner.independent_maximum(key, previous);
        let load_name =
            matches!(kind, "PowerLoad" | "StandardLoad") && key == "name" && value.is_string();
        if generated_optional(kind, key) || (fields.contains_key(key) && !maximum && !load_name) {
            continue;
        }
        let mut retained = value.clone();
        if let Some(factor) = factor
            && (maximum || POWER_FIELDS.contains(&key.as_str()))
        {
            scale(&mut retained, factor);
        }
        fields.insert(key.clone(), retained);
    }
    Ok(())
}

pub(super) fn preserve_unmapped(
    doc: &mut Value,
    original: &Value,
    warnings: &mut Diagnostics,
) -> Result<()> {
    let Some(source) = original.as_object() else {
        return Ok(());
    };
    let regenerated = live_ids(doc);
    for (key, value) in source {
        if !matches!(
            key.as_str(),
            "components" | "schema_version" | "name" | "frequency" | "ext"
        ) {
            doc[key] = value.clone();
        }
    }
    if let Some(components) = original["components"].as_object() {
        for (kind, rows) in components {
            if doc["components"].get(kind).is_none() {
                if !ELECTRICAL_KINDS.contains(&kind.as_str()) {
                    doc["components"][kind] = rows.clone();
                }
                continue;
            }
            if let (Some(old), Some(new)) =
                (rows.as_array(), doc["components"][kind].as_array_mut())
            {
                // Retained rows by id, built once per kind, so emitting an
                // edited document stays linear in the component count.
                let previous_by_id: BTreeMap<i64, &Value> = old
                    .iter()
                    .filter_map(|r| r["id"].as_i64().map(|id| (id, r)))
                    .collect();
                for row in new {
                    if let Some(previous) = row["id"]
                        .as_i64()
                        .and_then(|id| previous_by_id.get(&id).copied())
                    {
                        retain_fields(kind, row, previous)?;
                    }
                }
            }
        }
    }
    prune_references(doc, warnings);
    preserve_extensions(doc, original, &regenerated, warnings);
    Ok(())
}

fn live_ids(doc: &Value) -> BTreeSet<i64> {
    doc["components"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.values())
        .flat_map(|rows| rows.as_array().into_iter().flatten())
        .chain(
            doc["supplemental_attributes"]
                .as_array()
                .into_iter()
                .flatten(),
        )
        .filter_map(|row| row["id"].as_i64())
        .collect()
}

fn preserve_extensions(
    doc: &mut Value,
    original: &Value,
    regenerated: &BTreeSet<i64>,
    warnings: &mut Diagnostics,
) {
    let live = live_ids(doc);
    let mut removed = BTreeSet::new();
    if let Some(current) = doc["ext"].as_object_mut() {
        current.retain(|id, _| {
            let keep = id.parse().is_ok_and(|id| live.contains(&id));
            if !keep {
                removed.insert(id.clone());
            }
            keep
        });
    }
    for (id, fields) in original["ext"].as_object().into_iter().flatten() {
        if !id.parse().is_ok_and(|id| live.contains(&id)) {
            removed.insert(id.clone());
            continue;
        }
        for (namespace, value) in fields.as_object().into_iter().flatten() {
            if namespace == super::metadata::KEY {
                // Native UUID/type and unknown extension keys survive for live
                // identities. Typed fields and semantic markers are regenerated.
                for (key, value) in value.as_object().into_iter().flatten() {
                    if (!id.parse().is_ok_and(|id| regenerated.contains(&id))
                        || !super::metadata::WRITTEN_FIELDS.contains(&key.as_str()))
                        && doc["ext"][id][namespace].get(key).is_none()
                    {
                        doc["ext"][id][namespace][key] = value.clone();
                    }
                }
            } else if doc["ext"][id].get(namespace).is_none() {
                doc["ext"][id][namespace] = value.clone();
            }
        }
    }
    if !removed.is_empty() {
        warnings.push(
            &codes::EMIT_SIENNA.field_dropped,
            format!(
                "{} extension entries for removed components or attributes were omitted",
                removed.len()
            ),
        );
    }
}

fn prune_references(doc: &mut Value, warnings: &mut Diagnostics) {
    // Deleting a typed component also invalidates its memberships and opaque
    // dependents. Remove them transitively with explicit loss diagnostics.
    loop {
        let ids = live_ids(doc);
        let missing = |row: &Value| {
            REFERENCES.iter().any(|key| {
                row.get(*key)
                    .and_then(Value::as_i64)
                    .is_some_and(|id| !ids.contains(&id))
            })
        };
        let mut removed = 0;
        for rows in doc["components"]
            .as_object_mut()
            .into_iter()
            .flat_map(|m| m.values_mut())
        {
            if let Some(rows) = rows.as_array_mut() {
                let before = rows.len();
                rows.retain(|r| !missing(r));
                removed += before - rows.len();
            }
        }
        for (key, rows) in doc.as_object_mut().expect("document object") {
            if key.ends_with("_associations")
                && let Some(rows) = rows.as_array_mut()
            {
                let before = rows.len();
                rows.retain(|r| !missing(r));
                removed += before - rows.len();
            }
        }
        if removed == 0 {
            break;
        }
        warnings.push(&codes::EMIT_SIENNA.record_dropped, format!("{removed} retained components or associations reference deleted components and were omitted"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::{TransformerControl, TransformerControlMode as Mode};

    #[test]
    fn removing_controls_clears_every_field_written_by_the_adapter() {
        for version in 1..=4 {
            for mode in [
                Mode::Fixed,
                Mode::Voltage,
                Mode::ActiveFlow,
                Mode::ReactiveFlow,
                Mode::DcLineQuantity,
                Mode::AsymmetricActiveFlow,
            ] {
                let mut original = json!({"id":1, "rating_b":3.0, "rating_c":4.0});
                super::super::control::write(
                    &mut original,
                    &TransformerControl::new(mode),
                    version,
                )
                .unwrap();
                let mut fresh = json!({"id":1});
                retain_fields("TransformerCircuit", &mut fresh, &original).unwrap();
                assert_eq!(fresh, json!({"id":1}), "version {version} mode {mode:?}");
            }
        }
    }

    #[test]
    fn generated_fields_win_and_only_retained_powers_change_basis() {
        let original = json!({
            "id":2, "base_power":50.0, "power_units":"COMPONENT_BASE",
            "ramp_limits":{"up":0.2,"down":0.3},
            "reactive_power_limits":{"min":-1.0,"max":1.0},
            "active_power_flow":0.5, "metadata":{"label":"retained","value":0.2}
        });
        let mut fresh = json!({"id":2,"base_power":100.0,"power_units":"NATURAL_UNITS","active_power_flow":0.0});
        retain_fields("ThermalStandard", &mut fresh, &original).unwrap();
        assert_eq!(fresh["ramp_limits"], json!({"up":10.0,"down":15.0}));
        assert_eq!(fresh["active_power_flow"], 0.0);
        assert_eq!(fresh["metadata"], original["metadata"]);
        assert!(fresh.get("reactive_power_limits").is_none());
    }
}

//! PowerSystems.jl's serialized System layout. Stored electrical values use
//! device bases independently of the display units in `units_settings`.
use super::{
    BTreeMap, BalancedNetwork, Diagnostics, ELECTRICAL_KINDS, Result, SourceFormat, TextEmission,
    Value, base, codes, error, integer, json, limits, minmax, number, optional, positive,
    power_scale, push, retained, rows,
};
use crate::format::{TargetFormat, element_map};
use powerio_core::__implementation::ElementMapBuilder;
use powerio_core::RowRef;
use powerio_core::cim::deterministic_mrid;

pub(in crate::format) const EXTENSION: &str = "org.eigenergy.powerio.powersystems";
/// Fields that refer to another component: its UUID in PowerSystems output
/// and its Sienna id in the schema document.
const REFERENCE_FIELDS: &[&str] = &[
    "bus",
    "arc",
    "area",
    "load_zone",
    "from",
    "to",
    "dynamic_injector",
    "primary_star_arc",
    "secondary_star_arc",
    "tertiary_star_arc",
    "star_bus",
];
const POWER_FIELDS: &[&str] = &[
    "active_power",
    "active_power_losses",
    "reactive_power",
    "active_power_flow",
    "reactive_power_flow",
    "rating",
    "rating_b",
    "rating_c",
    "active_power_limits",
    "reactive_power_limits",
    "input_active_power_limits",
    "output_active_power_limits",
    "active_power_limits_from",
    "active_power_limits_to",
    "reactive_power_limits_from",
    "reactive_power_limits_to",
    "operational_flow_limit",
    "max_active_power",
    "max_reactive_power",
    "peak_active_power",
    "peak_reactive_power",
    "ramp_limits",
    "constant_active_power",
    "constant_reactive_power",
    "current_active_power",
    "current_reactive_power",
    "impedance_active_power",
    "impedance_reactive_power",
    "max_constant_active_power",
    "max_constant_reactive_power",
    "max_current_active_power",
    "max_current_reactive_power",
    "max_impedance_active_power",
    "max_impedance_reactive_power",
];
pub(super) fn scale(v: &mut Value, factor: f64) {
    if let Some(n) = v.as_f64() {
        *v = json!(n * factor);
    } else if let Some(o) = v.as_object_mut() {
        for value in o.values_mut() {
            scale(value, factor);
        }
    }
}
fn type_name(v: &Value) -> Result<&str> {
    v["__metadata__"]["type"]
        .as_str()
        .ok_or_else(|| error("PowerSystems component lacks type metadata"))
}
fn internal(id: &str) -> Value {
    json!({"uuid":{"value":id},"units_info":null,"ext":null})
}
fn uuid(kind: &str, id: &str) -> String {
    deterministic_mrid("https://powerio.org/powersystems", kind, id)
}

/// Capture the original control fields before changing units and renaming tap limits.
fn control_fields(row: &Value) -> Value {
    let mut fields = serde_json::Map::new();
    for field in [
        "controlled_voltage_limits",
        "controlled_reactive_power_flow_limits",
        "controlled_active_power_flow_limits",
        "number_of_tap_positions",
        "regulated_bus_number",
        "tap_ratio_limits",
    ] {
        if let Some(value) = row.get(field) {
            fields.insert(field.into(), value.clone());
        }
    }
    Value::Object(fields)
}

fn component_refs(doc: &Value) -> Result<BTreeMap<i64, String>> {
    let mut refs = BTreeMap::new();
    let mut used = super::BTreeSet::new();
    let mut fresh = Vec::new();
    for rows in doc["components"].as_object().expect("components").values() {
        for row in rows.as_array().expect("rows") {
            let id = integer(row, "id")?;
            if let Some(identity) = super::metadata::ext(doc, id)["native_uuid"].as_str() {
                if !used.insert(identity.to_owned()) {
                    return Err(error("duplicate retained native component UUID"));
                }
                refs.insert(id, identity.to_owned());
            } else {
                fresh.push(id);
            }
        }
    }
    for id in fresh {
        let mut identity = uuid("component", &id.to_string());
        let mut attempt = 0;
        while !used.insert(identity.clone()) {
            attempt += 1;
            identity = uuid("component", &format!("{id}:{attempt}"));
        }
        refs.insert(id, identity);
    }
    Ok(refs)
}
fn metadata(v: &mut Value, kind: &str, module: &str) {
    v["__metadata__"] = json!({"type":kind,"module":module});
}
pub(super) fn rename(v: &mut Value, from: &str, to: &str) {
    if let Some(x) = v.as_object_mut().and_then(|o| o.remove(from)) {
        v[to] = x;
    }
}
fn strip_metadata(v: &mut Value) {
    match v {
        Value::Object(o) => {
            o.remove("__metadata__");
            for value in o.values_mut() {
                strip_metadata(value);
            }
        }
        Value::Array(a) => {
            for value in a {
                strip_metadata(value);
            }
        }
        _ => {}
    }
}
fn decode_curve(v: &mut Value) {
    let kind = v["__metadata__"]["type"].as_str().unwrap_or("").to_owned();
    let (key, tag) = match kind.as_str() {
        "CostCurve" => ("variable_cost_type", "COST"),
        "FuelCurve" => ("variable_cost_type", "FUEL"),
        "InputOutputCurve" => ("curve_type", "INPUT_OUTPUT"),
        "IncrementalCurve" => ("curve_type", "INCREMENTAL"),
        "AverageRateCurve" => ("curve_type", "AVERAGE_RATE"),
        "LinearFunctionData" => ("function_type", "LINEAR"),
        "QuadraticFunctionData" => ("function_type", "QUADRATIC"),
        "PiecewiseLinearData" => ("function_type", "PIECEWISE_LINEAR"),
        "PiecewiseStepData" => ("function_type", "PIECEWISE_STEP"),
        _ => ("", ""),
    };
    if !key.is_empty() {
        v[key] = json!(tag);
    }
    if v["power_units"] == "DEVICE_BASE" {
        v["power_units"] = json!("COMPONENT_BASE");
    }
    if let Some(o) = v.as_object_mut() {
        o.remove("__metadata__");
        // Native value curves default input_at_zero to nothing.
        // Keep an explicit zero or other stated value.
        if key == "curve_type" && o.get("input_at_zero").is_some_and(Value::is_null) {
            o.remove("input_at_zero");
        }
        for value in o.values_mut() {
            decode_curve(value);
        }
    }
}
fn encode_curve(v: &mut Value) {
    let mut kind = None;
    for (field, names) in [
        (
            "variable_cost_type",
            &[("COST", "CostCurve"), ("FUEL", "FuelCurve")][..],
        ),
        (
            "curve_type",
            &[
                ("INPUT_OUTPUT", "InputOutputCurve"),
                ("INCREMENTAL", "IncrementalCurve"),
                ("AVERAGE_RATE", "AverageRateCurve"),
            ][..],
        ),
        (
            "function_type",
            &[
                ("LINEAR", "LinearFunctionData"),
                ("QUADRATIC", "QuadraticFunctionData"),
                ("PIECEWISE_LINEAR", "PiecewiseLinearData"),
                ("PIECEWISE_STEP", "PiecewiseStepData"),
            ][..],
        ),
    ] {
        if let Some(tag) = v.get(field).and_then(Value::as_str) {
            kind = names.iter().find(|(name, _)| *name == tag).map(|(_, k)| *k);
        }
        if let Some(o) = v.as_object_mut() {
            o.remove(field);
        }
    }
    if v["power_units"] == "COMPONENT_BASE" {
        v["power_units"] = json!("DEVICE_BASE");
    }
    if let Some(o) = v.as_object_mut() {
        for value in o.values_mut() {
            encode_curve(value);
        }
    }
    if let Some(kind) = kind {
        metadata(v, kind, "InfrastructureSystems");
    }
}
// PowerSystems serializes missing import and export offers as nothing.
// Omit the optional fields while the shared writer checks all numbers.
const OFFERS: [&str; 2] = ["import_offer_curves", "export_offer_curves"];

fn decode_cost(v: &mut Value) -> Result<()> {
    let kind = type_name(v)?.to_owned();
    let tag = match kind.as_str() {
        "ThermalGenerationCost" => "THERMAL",
        "HydroGenerationCost" => "HYDRO_GEN",
        "RenewableGenerationCost" => "RENEWABLE",
        "StorageCost" => "STORAGE",
        "ImportExportCost" => {
            let cost = v.as_object_mut().expect("tagged cost");
            for key in OFFERS {
                if cost.get(key).is_some_and(Value::is_null) {
                    cost.remove(key);
                }
            }
            "IMPORT_EXPORT"
        }
        _ => "UNMAPPED",
    };
    rename(v, "variable", "variable_operation_cost");
    decode_curve(v);
    v["cost_type"] = json!(tag);
    Ok(())
}
fn encode_cost(v: &mut Value) -> Result<()> {
    let kind = match v["cost_type"].as_str() {
        Some("THERMAL") => "ThermalGenerationCost",
        Some("HYDRO_GEN") => "HydroGenerationCost",
        Some("RENEWABLE") => "RenewableGenerationCost",
        Some("STORAGE") => "StorageCost",
        Some("IMPORT_EXPORT") => {
            let cost = v.as_object_mut().expect("tagged cost");
            for key in OFFERS {
                cost.entry(key).or_insert(Value::Null);
            }
            "ImportExportCost"
        }
        _ => return Err(error("unsupported PowerSystems cost type")),
    };
    v.as_object_mut().expect("cost object").remove("cost_type");
    rename(v, "variable_operation_cost", "variable");
    encode_curve(v);
    metadata(v, kind, "PowerSystems");
    Ok(())
}

#[allow(clippy::too_many_lines)] // Native component variants share the UUID and unit conversion pass.
pub(in crate::format) fn to_schema(root: &Value) -> Result<Value> {
    match root["data_format_version"].as_str() {
        Some("4.0.0" | "5.0.0") => {}
        other => {
            return Err(error(format!(
                "unsupported PowerSystems data_format_version {other:?}; supported: 4.0.0, 5.0.0"
            )));
        }
    }
    let system_base = positive(
        number(&root["units_settings"], "base_value")?,
        "system base",
    )?;
    let components = root["data"]["components"]
        .as_array()
        .ok_or_else(|| error("PowerSystems data.components must be an array"))?;
    let mut ids = BTreeMap::new();
    let mut bus_numbers = BTreeMap::new();
    for (i, row) in components.iter().enumerate() {
        let key = row["internal"]["uuid"]["value"]
            .as_str()
            .ok_or_else(|| error("component requires internal UUID"))?;
        if type_name(row)? == "ACBus" {
            bus_numbers.insert(key, integer(row, "number")?);
        }
        if ids
            .insert(
                key,
                i64::try_from(i + 1).map_err(|_| error("too many components"))?,
            )
            .is_some()
        {
            return Err(error("duplicate component UUID"));
        }
    }
    let mut doc = json!({"schema_version":"0.4.0","name":root["metadata"]["name"],"frequency":root["frequency"],"components":{},"supplemental_attributes":[],"supplemental_attribute_associations":[],"plant_associations":[],"combined_cycle_associations":[],"service_associations":[],"time_series_associations":[],"time_series_storage_file":null});
    if doc["frequency"].is_null() {
        doc["frequency"] = json!(60.0);
    }
    if doc["name"].is_null() {
        doc["name"] = json!("PowerSystems");
    }
    let mut next = i64::try_from(components.len() + 1).map_err(|_| error("too many components"))?;
    for original in components {
        // Keep the kind borrowed and skip the UUID wrapper and metadata
        // that the temporary schema would immediately discard.
        let mut kind = match type_name(original)? {
            "TwoTerminalHVDCLine" => "TwoTerminalGenericHVDCLine",
            other => other,
        };
        let mut row = Value::Object(
            original
                .as_object()
                .expect("typed component")
                .iter()
                .filter(|(field, _)| !matches!(field.as_str(), "internal" | "__metadata__"))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        );
        let key = original["internal"]["uuid"]["value"]
            .as_str()
            .expect("validated UUID");
        let id = ids[key];
        row["id"] = json!(id);
        for &field in REFERENCE_FIELDS {
            if row.get(field).is_some_and(|v| !v.is_null()) {
                let key = row[field]["value"]
                    .as_str()
                    .ok_or_else(|| error(format!("invalid {field} UUID reference")))?;
                row[field] = json!(
                    ids.get(key)
                        .ok_or_else(|| error(format!("missing component UUID {key}")))?
                );
            } else if let Some(o) = row.as_object_mut() {
                o.remove(field);
            }
        }
        if let Some(cost) = row.get_mut("operation_cost") {
            decode_cost(cost)?;
        }
        if let Some(loss) = row.get_mut("loss") {
            decode_curve(loss);
        }
        if row["status"].is_boolean() {
            row["status"] = json!(if row["status"] == true {
                "ONLINE"
            } else {
                "OFFLINE"
            });
        }
        strip_metadata(&mut row);
        // Resolve the extension once, then move it into the document.
        let mut ext = row
            .as_object_mut()
            .expect("component object")
            .remove("ext")
            .unwrap_or(Value::Null);
        if ext.is_null() {
            ext = json!({});
        }
        if !ext.is_object()
            || ext
                .get(super::metadata::KEY)
                .is_some_and(|v| !v.is_object())
        {
            return Err(error("PowerSystems component ext must contain objects"));
        }
        let metadata = &mut ext[super::metadata::KEY];
        if metadata.get("uid").is_none() {
            metadata["uid"] = json!(format!("powersystems:{key}"));
        }
        metadata["native_uuid"] = json!(key);
        let extra = metadata.as_object_mut().expect("validated ext");
        if let Some(target) = extra.remove("regulated_bus_uuid") {
            let number = target
                .as_str()
                .and_then(|uuid| bus_numbers.get(uuid))
                .ok_or_else(|| error("generator references missing regulated ACBus UUID"))?;
            extra.insert("regulated_bus".into(), json!(number));
        }
        // A transformer's secondary-terminal shunt names its transformer by
        // UUID in PowerSystems output; the Sienna reader expects the circuit id.
        if let Some(circuit) = extra
            .get("transformer_uuid")
            .and_then(Value::as_str)
            .and_then(|u| ids.get(u))
        {
            extra.remove("transformer_uuid");
            extra.insert("transformer_circuit".into(), json!(circuit));
        }
        // An unresolved extension marker is diagnosed by the shared reader;
        // the native shunt and its valid bus reference remain authoritative.
        for field in [
            "base_voltage_primary",
            "base_voltage_secondary",
            "base_voltage_tertiary",
        ] {
            if row.get(field).is_some_and(|v| v.is_null() || *v == 0.0) {
                row.as_object_mut().expect("row").remove(field);
            }
        }
        if metadata["branch_flow_absent"] == true
            && row["active_power_flow"] == 0.0
            && row["reactive_power_flow"] == 0.0
        {
            row.as_object_mut()
                .expect("row")
                .remove("active_power_flow");
            row.as_object_mut()
                .expect("row")
                .remove("reactive_power_flow");
        }
        row["base_power"] = json!(if matches!(
            kind,
            "Line" | "MonitoredLine" | "TwoTerminalGenericHVDCLine"
        ) {
            system_base
        } else {
            optional(&row, "base_power", system_base)?
        });
        row["power_units"] = json!("COMPONENT_BASE");
        row["parameter_units"] = json!("COMPONENT_BASE");
        match kind {
            "ACBus" => {
                if row.get("available").is_none() {
                    row["available"] = json!(row["bustype"] != "ISOLATED");
                }
            }
            "Arc" => {
                rename(&mut row, "from", "from_id");
                rename(&mut row, "to", "to_id");
            }
            "TwoTerminalGenericHVDCLine" => {
                let (lo, hi) = limits(&row, "active_power_limits_from", (0.0, 0.0))?;
                row["rating"] = json!(lo.abs().max(hi.abs()));
                row["operational_flow_limit"] = json!({"from_to_min":lo.max(0.0),"from_to_max":hi.max(0.0),"to_from_min":(-hi).max(0.0),"to_from_max":(-lo).max(0.0)});
                let curve = row["loss"].clone();
                row["loss"] = json!({"power_units":"COMPONENT_BASE","value_curve":curve});
            }
            "Line" => {
                metadata
                    .as_object_mut()
                    .expect("validated extension object")
                    .remove("native_kind");
            }
            "MonitoredLine" => {
                metadata["native_kind"] = json!("MonitoredLine");
                kind = "Line";
            }
            "SwitchedAdmittance" => {
                // Older format-5 runtimes omit these fields on serialization.
                // Explicit native fields always take precedence over the fallback.
                for field in ["control_mode", "regulated_bus_number"] {
                    if row.get(field).is_none()
                        && let Some(value) = metadata["switched_control_fields"].get(field)
                    {
                        row[field] = value.clone();
                    }
                }
                scale(&mut row["Y"], system_base);
                let y = row["Y"].clone();
                row["solved_admittance"] = y["imag"].clone();
                metadata["solved_conductance"] = y["real"].clone();
                if let Some(values) = row["Y_increase"].as_array_mut() {
                    for y in values {
                        scale(y, system_base);
                    }
                }
                let n = row["number_of_steps"].as_array().map_or(0, Vec::len);
                row["number_engaged"] = json!(vec![0; n]);
                row["admittance_units"] = json!("COMPONENT_MVAR");
                let key = if matches!(
                    row["control_mode"].as_str(),
                    Some(
                        "DISCRETE_REACTIVE_PLANT"
                            | "DISCRETE_REACTIVE_VSC"
                            | "DISCRETE_ADMITTANCE_REMOTE"
                            | "DISCRETE_REACTIVE_FACTS"
                    )
                ) {
                    "reactive_power_range_limits"
                } else {
                    "voltage_limits"
                };
                row[key] = row
                    .get("admittance_limits")
                    .cloned()
                    .unwrap_or_else(|| minmax(1.0, 1.0));
            }
            "FixedAdmittance" => {
                scale(&mut row["Y"], system_base);
                row["admittance_units"] = json!("COMPONENT_MVAR");
            }
            "Transformer2W" | "TapTransformer" | "PhaseShiftingTransformer" => {
                let mut shunt = row
                    .as_object_mut()
                    .expect("object")
                    .remove("primary_shunt")
                    .unwrap_or(json!({"real":0.0,"imag":0.0}));
                if let Some(susceptance) = shunt.as_f64() {
                    // Native 4.x stores positive inductive shunt susceptance.
                    shunt = json!({"real":0.0,"imag":-susceptance});
                }
                let name = row["name"].clone();
                rename(&mut row, "α", "alpha");
                if row.get("alpha").is_none() {
                    row["alpha"] = json!(clock_angle(&row, "winding_group_number")?);
                }
                rename(&mut row, "tap_limits", "tap_ratio_limits");
                if let Some(setpoint) = row.get("voltage_setpoint").and_then(Value::as_f64) {
                    let offset = &metadata["voltage_band_offsets"];
                    row["controlled_voltage_limits"] = minmax(
                        setpoint + optional(offset, "min", 0.0)?,
                        setpoint + optional(offset, "max", 0.0)?,
                    );
                }
                if let Some(extra) = metadata["control_fields"].as_object() {
                    for (field, value) in extra {
                        if row.get(field).is_none() {
                            row[field] = value.clone();
                        }
                    }
                }
                row["tap"] = json!(optional(&row, "tap", 1.0)?);
                let parent = json!({"id":next,"name":name,"circuit":id,"magnetizing_shunt":shunt,"admittance_units":"COMPONENT_BASE","shunt_location":"PRIMARY"});
                next += 1;
                push(&mut doc, "TwoWindingTransformer", parent);
                kind = "TransformerCircuit";
            }
            "Transformer3W" | "PhaseShiftingTransformer3W" => {
                super::powersystems_three_winding::decode(
                    &mut row,
                    metadata,
                    &mut doc,
                    &mut next,
                    system_base,
                )?;
                kind = "ThreeWindingTransformer";
            }
            "EnergyReservoirStorage" => {
                let capacity = number(&row, "storage_capacity")? * base(&row)?;
                row["storage_capacity"] = json!(capacity);
                row["energy_units"] = json!("MWH");
            }
            _ => {}
        }
        doc["ext"][id.to_string()] = ext;
        push(&mut doc, kind, row);
    }
    Ok(doc)
}

pub(in crate::format) fn read(
    root: &Value,
    name: Option<&str>,
    warnings: &mut Diagnostics,
) -> Result<BalancedNetwork> {
    let doc = to_schema(root)?;
    if root["data"]["components"].as_array().is_some_and(|rows| {
        rows.iter().any(|row| {
            row["__metadata__"]["type"] == "SwitchedAdmittance"
                && ["control_mode", "regulated_bus_number"]
                    .iter()
                    .any(|field| {
                        row.get(*field).is_none()
                            && row["ext"][super::metadata::KEY]["switched_control_fields"]
                                .get(*field)
                                .is_some()
                    })
        })
    }) {
        retained(
            warnings,
            "switched-shunt controls restored from ext; the native consumer did not serialize these control fields",
        );
    }
    let mut net = super::read(&doc, name, 4, warnings)?;
    if rows(&doc, "Line")?
        .iter()
        .any(|r| r.get("flow_limits").is_some())
    {
        retained(
            warnings,
            "MonitoredLine directional flow limits remain in the native extension; the electrical branch retains its thermal rating",
        );
    }
    net.tables_mut().source_format = SourceFormat::PowerSystemsJson;
    if root["data"].get("time_series_storage_file").is_some()
        || root["data"]["masked_components"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
    {
        retained(
            warnings,
            "PowerSystems companion data and masked components remain in the retained document outside the electrical projection",
        );
    }
    Ok(net)
}

#[allow(clippy::too_many_lines)] // Serialize component variants after common reference resolution.
pub(in crate::format) fn write(
    net: &BalancedNetwork,
    original: Option<&Value>,
) -> Result<TextEmission> {
    let schema = original.map(to_schema).transpose()?;
    let mut written = super::WrittenIds::default();
    let (mut doc, warnings) =
        super::write_document(net, 4, schema.as_ref(), true, Some(&mut written))?;
    drop(schema);
    let mut output = TextEmission::new(String::new(), warnings);
    let mut winding_warnings = Diagnostics::new();
    super::powersystems_three_winding::prepare(&mut doc, net.base_mva(), &mut winding_warnings)?;
    output.diagnostics.extend(winding_warnings.into_records());
    deduplicate_arcs(&mut doc)?;
    let mut components = Vec::new();
    let mut positions = Positions::default();
    let refs = component_refs(&doc)?;
    // Resolve cross-references before consuming the component tables.
    // Keep the parent rows alive while transforming their circuits.
    let mut groups = std::mem::take(doc["components"].as_object_mut().expect("components"));
    let parent_rows = groups
        .get_mut("TwoWindingTransformer")
        .map_or_else(|| Value::Array(Vec::new()), Value::take);
    let parents: BTreeMap<_, _> = parent_rows
        .as_array()
        .ok_or_else(|| error("components.TwoWindingTransformer must be an array"))?
        .iter()
        .map(|r| Ok((integer(r, "circuit")?, r)))
        .collect::<Result<_>>()?;
    for (kind, records) in groups {
        if kind == "TwoWindingTransformer" {
            continue;
        }
        if kind == "ThreeWindingTransformer" {
            return Err(error(
                "PowerSystems emission of three-winding equipment requires explicit star conversion",
            ));
        }
        if !ELECTRICAL_KINDS.contains(&kind.as_str())
            && !matches!(
                kind.as_str(),
                "Transformer3W" | "PhaseShiftingTransformer3W"
            )
        {
            output.push(
                &codes::EMIT_SIENNA.record_dropped,
                format!("PowerSystems: retained {kind} components have no native writer"),
            );
            continue;
        }
        let Value::Array(rows) = records else {
            return Err(error(format!("components.{kind} must be an array")));
        };
        for mut row in rows {
            let id = integer(&row, "id")?;
            let ext = doc["ext"]
                .get_mut(id.to_string())
                .filter(|v| v.is_object())
                .map_or_else(|| json!({}), Value::take);
            let flow_absent = matches!(kind.as_str(), "Line" | "TransformerCircuit")
                && row.get("active_power_flow").is_none()
                && row.get("reactive_power_flow").is_none();
            let controls = (kind == "TransformerCircuit").then(|| control_fields(&row));
            let mut native_kind = kind.as_str();
            let component_base = if matches!(
                kind.as_str(),
                "Line"
                    | "TransformerCircuit"
                    | "Area"
                    | "LoadZone"
                    | "FixedAdmittance"
                    | "TwoTerminalGenericHVDCLine"
            ) {
                net.base_mva()
            } else {
                base(&row)?
            };
            let factor = power_scale(&row).unwrap_or(1.0) / component_base;
            for key in POWER_FIELDS {
                if let Some(value) = row.get_mut(*key) {
                    // A retained limit pair can contain numeric vendor data.
                    // Only its endpoints are powers on the component base.
                    if matches!(*key, "active_power_limits" | "reactive_power_limits")
                        && let Some(pair) = value.as_object_mut()
                    {
                        for end in ["min", "max"] {
                            if let Some(bound) = pair.get_mut(end) {
                                scale(bound, factor);
                            }
                        }
                    } else {
                        scale(value, factor);
                    }
                }
            }
            // PowerSystems recognizes its unbounded marker by exact equality,
            // so undo the rounding the base change may add.
            if matches!(kind.as_str(), "Line" | "TransformerCircuit") {
                for key in ["rating", "rating_b", "rating_c"] {
                    if let Some(rating) = row.get_mut(key)
                        && rating.as_f64().is_some_and(super::is_infinite_bound)
                    {
                        *rating = json!(super::INFINITE_BOUND);
                    }
                }
            }
            if kind == "Line"
                && ext[super::metadata::KEY]["native_kind"] == "MonitoredLine"
                && row.get("flow_limits").is_some()
            {
                native_kind = "MonitoredLine";
            }
            if kind == "SwitchedAdmittance" {
                row["Y"] = json!({
                    "real": optional(&ext[super::metadata::KEY], "solved_conductance", 0.0)? / net.base_mva(),
                    "imag": number(&row, "solved_admittance")? / net.base_mva()
                });
                if let Some(values) = row["Y_increase"].as_array_mut() {
                    for y in values {
                        scale(y, 1.0 / net.base_mva());
                    }
                }
                let n = row["number_of_steps"].as_array().map_or(0, Vec::len);
                row["initial_status"] = json!(vec![0; n]);
                row["admittance_limits"] = row
                    .get("voltage_limits")
                    .or_else(|| row.get("reactive_power_range_limits"))
                    .cloned()
                    .unwrap_or_else(|| minmax(1.0, 1.0));
                output.push(&codes::EMIT_SIENNA.field_dropped,"PowerSystems 5.9 omits switched-shunt control mode and remote regulation; ext retains those fields. Consumers whose Ybus excludes switched admittances must include the initial injection separately");
            }
            if kind == "EnergyReservoirStorage" {
                scale(&mut row["storage_capacity"], 1.0 / component_base);
            }
            if kind == "FixedAdmittance" {
                scale(&mut row["Y"], 1.0 / net.base_mva());
            }
            if kind == "TwoTerminalGenericHVDCLine" {
                let limit = &row["operational_flow_limit"];
                let lo = if number(limit, "to_from_max")? > 0.0 {
                    -number(limit, "to_from_max")?
                } else {
                    number(limit, "from_to_min")?
                };
                let hi = if number(limit, "from_to_max")? > 0.0 {
                    number(limit, "from_to_max")?
                } else {
                    -number(limit, "to_from_min")?
                };
                row["active_power_limits_from"] = minmax(lo, hi);
                let loss_base = if row["loss"]["power_units"] == "NATURAL_UNITS" {
                    1.0 / net.base_mva()
                } else {
                    1.0
                };
                let mut curve = row["loss"]["value_curve"].clone();
                scale(&mut curve["function_data"]["constant_term"], loss_base);
                let constant = number(&curve["function_data"], "constant_term")?;
                let rate = number(&curve["function_data"], "proportional_term")?;
                row["active_power_limits_to"] =
                    minmax(-hi * (1.0 - rate) + constant, -lo * (1.0 - rate) + constant);
                row["loss"] = curve;
                row.as_object_mut()
                    .expect("row")
                    .remove("operational_flow_limit");
                row.as_object_mut().expect("row").remove("rating");
            }
            if kind == "TransformerCircuit" {
                let parent = parents
                    .get(&id)
                    .ok_or_else(|| error("PowerSystems transformer circuit lacks parent"))?;
                native_kind = if optional(&row, "alpha", 0.0)? == 0.0 {
                    "TapTransformer"
                } else {
                    "PhaseShiftingTransformer"
                };
                row["name"] = parent["name"].clone();
                row["primary_shunt"] = parent["magnetizing_shunt"].clone();
                rename(&mut row, "alpha", "α");
                if native_kind == "PhaseShiftingTransformer" && row.get("α").is_none() {
                    row["α"] = json!(0.0);
                }
                row["active_power_flow"] = json!(optional(&row, "active_power_flow", 0.0)?);
                row["reactive_power_flow"] = json!(optional(&row, "reactive_power_flow", 0.0)?);
                if row.get("control_objective").is_none() {
                    row["control_objective"] = json!("UNDEFINED");
                } else {
                    output.push(&codes::EMIT_SIENNA.field_dropped, "PowerSystems native transformer control carries its objective and available actuator settings; additional target bounds remain in ext");
                }
                rename(&mut row, "tap_ratio_limits", "tap_limits");
                if let Some(band) = row.get("controlled_voltage_limits") {
                    row["voltage_setpoint"] =
                        json!(f64::midpoint(number(band, "min")?, number(band, "max")?));
                }
            }
            if kind == "Arc" {
                rename(&mut row, "from_id", "from");
                rename(&mut row, "to_id", "to");
            }
            if kind == "Line" {
                row["active_power_flow"] = json!(optional(&row, "active_power_flow", 0.0)?);
                row["reactive_power_flow"] = json!(optional(&row, "reactive_power_flow", 0.0)?);
            }
            if matches!(kind.as_str(), "ThermalStandard" | "ThermalMultiStart") {
                row["status"] = json!(row["status"] == "ONLINE");
                if row.get("ramp_limits").is_none() {
                    row["ramp_limits"] = Value::Null;
                }
            }
            if matches!(
                kind.as_str(),
                "ThermalStandard" | "ThermalMultiStart" | "Source"
            ) && row.get("reactive_power_limits").is_none()
            {
                row["reactive_power_limits"] = Value::Null;
            }
            if let Some(cost) = row.get_mut("operation_cost") {
                encode_cost(cost)?;
            }
            if let Some(loss) = row.get_mut("loss") {
                encode_curve(loss);
            }
            for &field in REFERENCE_FIELDS {
                if let Some(target) = row.get(field).and_then(Value::as_i64) {
                    row[field] = json!({"value":refs.get(&target).ok_or_else(||error("missing PowerSystems reference"))?});
                }
            }
            row["internal"] = internal(&refs[&id]);
            row["ext"] = ext;
            if let Some(extra) = row["ext"]
                .get_mut(super::metadata::KEY)
                .and_then(Value::as_object_mut)
                && let Some(target) = extra.remove("regulated_bus_component")
            {
                let uuid = target
                    .as_i64()
                    .and_then(|id| refs.get(&id))
                    .ok_or_else(|| error("generator references missing regulated ACBus"))?;
                extra.insert("regulated_bus_uuid".into(), json!(uuid));
            }
            // PowerSystems components have no Sienna ids: a secondary-terminal
            // shunt names its transformer by the UUID that circuit is written with.
            if kind == "FixedAdmittance"
                && let Some(circuit) =
                    row["ext"][super::metadata::KEY]["transformer_circuit"].as_i64()
            {
                let uuid = refs.get(&circuit).ok_or_else(|| {
                    error("secondary shunt references a missing transformer circuit")
                })?;
                let extra = row["ext"][super::metadata::KEY]
                    .as_object_mut()
                    .expect("ext object");
                extra.remove("transformer_circuit");
                extra.insert("transformer_uuid".into(), json!(uuid));
            }
            if flow_absent {
                row["ext"][super::metadata::KEY]["branch_flow_absent"] = json!(true);
            }
            if kind == "SwitchedAdmittance" {
                row["ext"][super::metadata::KEY]["switched_control_fields"] = json!({
                    "control_mode": row["control_mode"],
                    "regulated_bus_number": row["regulated_bus_number"]
                });
            }
            if let Some(controls) = controls {
                if let Some(band) = controls.get("controlled_voltage_limits") {
                    let lo = number(band, "min")?;
                    let hi = number(band, "max")?;
                    let mid = lo.midpoint(hi);
                    row["ext"][super::metadata::KEY]["voltage_band_offsets"] =
                        minmax(lo - mid, hi - mid);
                }
                row["ext"][super::metadata::KEY]["control_fields"] = controls;
            }
            for key in [
                "id",
                "power_units",
                "parameter_units",
                "admittance_units",
                "energy_units",
            ] {
                row.as_object_mut().expect("row").remove(key);
            }
            metadata(&mut row, native_kind, "PowerSystems");
            positions.record(id, native_kind, components.len(), &row);
            components.push(row);
        }
    }
    positions.disambiguate(&mut components, &mut output);
    if positions
        .names
        .get("ACBus")
        .is_some_and(|names| names.keys().any(|name| name.contains("->")))
    {
        check_arc_names(&components)?;
    }
    // Move the native rows into their original position in the object.
    // Interpolating the vector in json! serializes the entire tree again.
    let mut root = json!({
        "data_format_version": "5.0.0",
        "frequency": net.base_frequency(),
        "runchecks": true,
        "metadata": {"name":net.name(), "description":null},
        "units_settings": {"base_value":net.base_mva(), "unit_system":"SYSTEM_BASE"},
        "internal": internal(&uuid("system", net.name())),
        "data": {
            "components": null,
            "masked_components": [],
            "subsystems": {},
            "internal": internal(&uuid("data", net.name())),
            "time_series_compression_enabled": false,
            "time_series_in_memory": false
        }
    });
    root["data"]["components"] = Value::Array(components);
    if original.is_some() {
        output.push(&codes::EMIT_SIENNA.field_dropped,"PowerSystems fresh output contains the edited electrical model; external time-series, services and supplemental associations require separate emission");
    }
    metadata(
        &mut root["units_settings"],
        "SystemUnitsSettings",
        "InfrastructureSystems",
    );
    output.text = serde_json::to_string_pretty(&root).map_err(|e| error(e.to_string()))?;
    Ok(output.with_element_map(positions.element_map(net, &written)))
}

/// Where each component landed in `data.components`: its `__metadata__.type`,
/// its position among the components of that type, and its name.
#[derive(Default)]
struct Positions {
    rows: BTreeMap<i64, (usize, RowRef)>,
    per_type: BTreeMap<String, usize>,
    names: BTreeMap<String, BTreeMap<String, usize>>,
}

impl Positions {
    fn record(&mut self, id: i64, kind: &str, position: usize, row: &Value) {
        let index = self.per_type.entry(kind.to_owned()).or_default();
        let mut target = RowRef::new(kind, *index);
        if let Some(name) = row["name"].as_str() {
            *self
                .names
                .entry(kind.to_owned())
                .or_default()
                .entry(name.to_owned())
                .or_default() += 1;
            target.key = Some(name.to_owned());
        }
        self.rows.insert(id, (position, target));
        *index += 1;
    }

    /// Reserve all original names before assigning any suffixes. Use the final
    /// native type (e.g. TapTransformer), since PowerSystems indexes by type
    /// and name. UUID references do not depend on the spelling.
    fn disambiguate(&mut self, components: &mut [Value], output: &mut TextEmission) {
        let mut duplicates = Vec::new();
        for (&id, (position, target)) in &mut self.rows {
            let Some(name) = &target.key else { continue };
            if self.names[&target.table][name] == 1 {
                continue;
            }
            let row = &components[*position];
            let base = if let Some(number) = row["number"].as_i64() {
                format!("{name} {number}")
            } else if let Some(uid) = row["ext"][super::metadata::KEY]["uid"].as_str() {
                format!("{name} {uid}")
            } else {
                format!("{name} {id}")
            };
            duplicates.push((base, *position, target));
        }
        // Two different name/UID splits can propose the same spelling.
        // Resolve those ties independently of the input table order.
        duplicates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.2.key.cmp(&b.2.key)));
        for (base, position, target) in duplicates {
            let kind = &target.table;
            let used = self.names.get_mut(kind).expect("recorded name");
            let name = target.key.as_mut().expect("duplicate name");
            let mut unique = base.clone();
            let mut attempt = 1;
            while used.contains_key(&unique) {
                attempt += 1;
                unique = format!("{base} ({attempt})");
            }
            used.insert(unique.clone(), 1);
            output.push(
                &codes::EMIT_SIENNA.value_substituted,
                format!(
                    "PowerSystems {kind} row {} renamed duplicate {name:?} to {unique:?}",
                    target.index
                ),
            );
            components[position]["name"] = Value::String(unique.clone());
            *name = unique;
        }
    }

    fn row(&self, id: i64) -> Option<RowRef> {
        self.rows.get(&id).map(|(_, row)| row.clone())
    }

    fn element_map(&self, net: &BalancedNetwork, written: &super::WrittenIds) -> ElementMapBuilder {
        let mut map = element_map::builder(net, TargetFormat::PowerSystemsJson);
        for (position, id) in written.buses.iter().enumerate() {
            if let Some(row) = self.row(*id) {
                map.bus(position, row);
            }
        }
        // Each branch's arc keeps its from and to buses: deduplication shares
        // an arc only between devices with the same ordered pair.
        for (position, id) in written.branches.iter().enumerate() {
            if let Some(row) = self.row(*id) {
                map.branch(position, row, false);
            }
        }
        for (position, id) in written.generators.iter().enumerate() {
            if let Some(row) = self.row(*id) {
                map.generator(position, row);
            }
        }
        map
    }
}

/// An Arc has no writable name. Even unique bus names can yield the same
/// "from -> to" if a bus name contains the separator.
fn check_arc_names(components: &[Value]) -> Result<()> {
    let buses: BTreeMap<_, _> = components
        .iter()
        .filter(|row| row["__metadata__"]["type"] == "ACBus")
        .map(|row| {
            (
                row["internal"]["uuid"]["value"].as_str(),
                row["name"].as_str(),
            )
        })
        .collect();
    let mut used = super::BTreeSet::new();
    for arc in components
        .iter()
        .filter(|row| row["__metadata__"]["type"] == "Arc")
    {
        let bus = |end: &str| {
            buses
                .get(&arc[end]["value"].as_str())
                .copied()
                .flatten()
                .ok_or_else(|| error("PowerSystems Arc references a missing bus name"))
        };
        let name = format!("{} -> {}", bus("from")?, bus("to")?);
        if used.contains(&name) {
            return Err(error(format!(
                "PowerSystems Arc name {name:?} is ambiguous. Rename a bus containing '->'"
            )));
        }
        used.insert(name);
    }
    Ok(())
}

// PowerSystems derives Arc names from endpoints, so parallel devices share one.
fn deduplicate_arcs(doc: &mut Value) -> Result<()> {
    let mut by_pair = BTreeMap::new();
    let mut replacements = BTreeMap::new();
    for row in rows(doc, "Arc")? {
        let id = integer(row, "id")?;
        let canonical = *by_pair
            .entry((integer(row, "from_id")?, integer(row, "to_id")?))
            .or_insert(id);
        replacements.insert(id, canonical);
    }
    for records in doc["components"]
        .as_object_mut()
        .expect("components")
        .values_mut()
    {
        for row in records
            .as_array_mut()
            .ok_or_else(|| error("component table must be an array"))?
        {
            for field in [
                "arc",
                "primary_star_arc",
                "secondary_star_arc",
                "tertiary_star_arc",
            ] {
                if let Some(id) = row.get(field).and_then(Value::as_i64)
                    && let Some(canonical) = replacements.get(&id)
                {
                    row[field] = json!(canonical);
                }
            }
        }
    }
    if let Some(arcs) = doc["components"]
        .get_mut("Arc")
        .and_then(Value::as_array_mut)
    {
        arcs.retain(|a| a["id"].as_i64().is_some_and(|id| replacements[&id] == id));
    }
    Ok(())
}

pub(super) fn clock_angle(row: &Value, field: &str) -> Result<f64> {
    let Some(group) = row.get(field).and_then(Value::as_str) else {
        return Ok(0.0);
    };
    if group == "UNDEFINED" {
        return Ok(0.0);
    }
    let clock = group
        .strip_prefix("GROUP_")
        .and_then(|s| s.parse::<u8>().ok())
        .filter(|n| *n <= 12)
        .ok_or_else(|| error("invalid winding clock group"))?;
    Ok(-f64::from(clock) * std::f64::consts::PI / 6.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn condenser_losses_return_to_the_native_base_after_edits() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/data/case9.m");
        let case = crate::format::test_parse::parse_file(path, None)
            .unwrap()
            .network;
        let mut doc: Value = serde_json::from_str(&write(&case, None).unwrap().text).unwrap();
        let row = doc["data"]["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|r| r["__metadata__"]["type"] == "ThermalStandard")
            .unwrap();
        row["__metadata__"]["type"] = json!("SynchronousCondenser");
        row["base_power"] = json!(50.0);
        row["active_power_losses"] = json!(0.02);
        for key in [
            "operation_cost",
            "active_power",
            "active_power_limits",
            "status",
        ] {
            row.as_object_mut().unwrap().remove(key);
        }
        let mut net = read(&doc, None, &mut Diagnostics::new()).unwrap();
        net.loads_mut()[0].p = 7.5;
        let full = write(&net, Some(&doc)).unwrap();
        super::super::retention::powersystems(&mut doc);
        let compact = write(&net, Some(&doc)).unwrap();
        assert_eq!(compact.text, full.text);
        let output: Value = serde_json::from_str(&compact.text).unwrap();
        let condenser = output["data"]["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["__metadata__"]["type"] == "SynchronousCondenser")
            .unwrap();
        assert_eq!(condenser["active_power_losses"], 0.02);
    }

    #[test]
    fn a_retained_native_curve_keeps_zero_distinct_from_nothing() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/data/case9.m");
        let net = crate::format::test_parse::parse_file(path, None)
            .unwrap()
            .network;
        let mut doc: Value = serde_json::from_str(&write(&net, None).unwrap().text).unwrap();
        let mut expected = BTreeMap::new();
        for (row, value) in doc["data"]["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .filter(|r| r["__metadata__"]["type"] == "ThermalStandard")
            .zip([Value::Null, json!(0.0), json!(2.5)])
        {
            expected.insert(row["name"].as_str().unwrap().to_owned(), value.clone());
            let cost = &mut row["operation_cost"]["variable"];
            cost["value_curve"]["input_at_zero"] = value;
            cost["vom_cost"]["input_at_zero"] = Value::Null;
        }
        assert_eq!(expected.len(), 3);
        let mut net = read(&doc, None, &mut Diagnostics::new()).unwrap();
        let output: Value = serde_json::from_str(&write(&net, Some(&doc)).unwrap().text).unwrap();
        for row in output["data"]["components"].as_array().unwrap() {
            if row["__metadata__"]["type"] == "ThermalStandard" {
                let value = expected.remove(row["name"].as_str().unwrap()).unwrap();
                let cost = &row["operation_cost"]["variable"];
                assert_eq!(cost["value_curve"]["input_at_zero"], value);
                assert!(cost["vom_cost"]["input_at_zero"].is_null());
            }
        }
        assert!(expected.is_empty());
        // Freshly computed numeric fields must still reject NaN.
        net.generators_mut()[0].cost.as_mut().unwrap().coeffs[0] = f64::NAN;
        let err = write(&net, Some(&doc)).unwrap_err().to_string();
        assert!(
            err.contains("nonfinite numeric output") && err.contains("quadratic_term"),
            "{err}"
        );
    }

    #[test]
    fn absent_native_source_offers_round_trip_as_nothing() {
        let mut cost = json!({"__metadata__":{"type":"ImportExportCost","module":"PowerSystems"},
            "import_offer_curves":null, "export_offer_curves":null,
            "energy_import_weekly_limit":0.0,"energy_export_weekly_limit":1e6});
        let original = cost.clone();
        decode_cost(&mut cost).unwrap();
        assert!(!super::super::has_null(&cost));
        encode_cost(&mut cost).unwrap();
        assert_eq!(cost, original);
    }

    #[test]
    fn duplicate_names_reserve_unique_names_and_key_the_written_rows() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/data/case4par.m");
        let mut net = crate::format::test_parse::parse_file(path, None)
            .unwrap()
            .network;
        for (bus, name) in
            net.buses_mut()
                .iter_mut()
                .zip(["twin", "twin", "twin 10", "twin 10 (2)"])
        {
            bus.name = Some(name.into());
        }
        for i in [0, 1, 2] {
            net.branches_mut()[i].name = Some("twin".into());
            net.branches_mut()[i].uid = Some(format!("link-{i}"));
        }
        for _ in 0..2 {
            let written = write(&net, None).unwrap();
            let doc: Value = serde_json::from_str(&written.text).unwrap();
            let mut diagnostics = Vec::new();
            let map = element_map::finish(written.element_map, &mut diagnostics)
                .unwrap()
                .unwrap();
            let names: BTreeMap<_, _> = net
                .buses()
                .iter()
                .zip(map.bus())
                .map(|(bus, (_, row))| (bus.id.0, row.unwrap().key.as_deref().unwrap()))
                .collect();
            assert_eq!(
                names,
                BTreeMap::from([
                    (10, "twin 10 (3)"),
                    (20, "twin 20"),
                    (30, "twin 10"),
                    (40, "twin 10 (2)")
                ])
            );
            let mut seen = super::super::BTreeSet::new();
            for row in doc["data"]["components"].as_array().unwrap() {
                if let Some(name) = row["name"].as_str() {
                    assert!(seen.insert((type_name(row).unwrap(), name)));
                }
            }
            // A transformer may still have the same name as a line.
            assert_eq!(
                map.branch().nth(2).unwrap().1.unwrap().key.as_deref(),
                Some("twin")
            );
            for (uid, row) in map.branch().take(2) {
                let row = row.unwrap();
                assert_eq!(row.key.as_deref().unwrap(), format!("twin {uid}"));
                assert!(seen.contains(&("Line", row.key.as_deref().unwrap())));
            }
            assert_eq!(
                written
                    .diagnostics
                    .iter()
                    .filter(|d| d.message().contains("renamed duplicate"))
                    .count(),
                4
            );
            net.buses_mut().reverse();
            net.branches_mut().swap(0, 1);
        }
    }

    #[test]
    fn competing_suffixes_do_not_depend_on_record_order() {
        let mut rows = vec![
            json!({"name":"A", "ext":{(super::super::metadata::KEY):{"uid":"B C"}}}),
            json!({"name":"A", "ext":{(super::super::metadata::KEY):{"uid":"D"}}}),
            json!({"name":"A B", "ext":{(super::super::metadata::KEY):{"uid":"C"}}}),
            json!({"name":"A B", "ext":{(super::super::metadata::KEY):{"uid":"E"}}}),
        ];
        for _ in 0..2 {
            let mut positions = Positions::default();
            for (index, row) in rows.iter().enumerate() {
                positions.record(i64::try_from(index).unwrap(), "Line", index, row);
            }
            let mut components = rows.clone();
            positions.disambiguate(
                &mut components,
                &mut TextEmission::new(String::new(), Diagnostics::new()),
            );
            for row in components {
                match row["ext"][super::super::metadata::KEY]["uid"]
                    .as_str()
                    .unwrap()
                {
                    "B C" => assert_eq!(row["name"], "A B C"),
                    "C" => assert_eq!(row["name"], "A B C (2)"),
                    _ => (),
                }
            }
            rows.reverse();
        }
    }

    #[test]
    fn ambiguous_derived_arc_names_are_refused() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/data/case4par.m");
        let mut net = crate::format::test_parse::parse_file(path, None)
            .unwrap()
            .network;
        for names in [["A -> B", "C", "A", "B -> C"], ["A", "-> C", "A ->", "C"]] {
            for (bus, name) in net.buses_mut().iter_mut().zip(names) {
                bus.name = Some(name.into());
            }
            assert!(
                write(&net, None)
                    .unwrap_err()
                    .to_string()
                    .contains("ambiguous")
            );
        }
    }

    #[test]
    fn fresh_component_uuid_does_not_collide_with_a_retained_uuid() {
        let retained = uuid("component", "1");
        let doc = json!({"components":{"ACBus":[{"id":1},{"id":2}]},
            "ext":{"2":{"org.eigenergy.powerio":{"native_uuid":retained}}}});
        let refs = component_refs(&doc).unwrap();
        assert_eq!(refs[&2], retained);
        assert_ne!(refs[&1], refs[&2]);
        assert_eq!(refs, component_refs(&doc).unwrap());
    }

    #[test]
    fn duplicate_retained_uuids_are_rejected() {
        let doc = json!({"components":{"ACBus":[{"id":1},{"id":2}]},
            "ext":{"1":{"org.eigenergy.powerio":{"native_uuid":"same"}},
                "2":{"org.eigenergy.powerio":{"native_uuid":"same"}}}});
        assert!(component_refs(&doc).is_err());
    }
}

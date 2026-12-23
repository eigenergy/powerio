//! Only fields without a Sienna schema counterpart belong in `ext`.
//! Electrical fields with a native counterpart always come from that field.
use super::{Result, Value, error, integer};
use crate::network::{
    Area, Branch, Bus, Generator, Hvdc, Load, Shunt, Storage, Transformer3W, caps_serde,
};
use powerio_core::__implementation::nonfinite::{NonFiniteDe, NonFiniteSer};
use serde::{Deserialize, Serialize};

pub(super) const KEY: &str = "org.eigenergy.powerio";

/// A component's PowerIO namespace in a document's `ext` map, or null.
pub(super) fn ext(doc: &Value, id: impl std::fmt::Display) -> &Value {
    &doc["ext"][id.to_string()][KEY]
}

/// A component's PowerIO namespace for writing, created on first use.
pub(super) fn ext_mut(doc: &mut Value, id: impl std::fmt::Display) -> &mut Value {
    &mut doc["ext"][id.to_string()][KEY]
}

// These describe the current typed value or generated equipment. Never restore
// an old value merely because the current writer deliberately omitted it.
pub(super) const WRITTEN_FIELDS: &[&str] = &[
    "uid",
    "name",
    "extras",
    "rating_sets",
    "angmin",
    "angmax",
    "section_count",
    "control",
    "vg",
    "bus_vm",
    "voltage_regulation_on",
    "regulated_bus",
    "regulated_bus_component",
    "regulated_bus_uuid",
    "caps",
    "number",
    "slack_bus",
    "tolerance",
    "area_type",
    "cost",
    "vf",
    "vt",
    "qf",
    "qt",
    "pt",
    "operation_cost_absent",
    "branch_flow_absent",
    "to_terminal_power",
    "transformer_circuit",
    "voltage_level_line",
    "transformer_uuid",
    "implicit",
    "rmpct",
    "regulating_terminal",
    "solved_conductance",
    "switched_control_fields",
    "voltage_band_offsets",
    "control_fields",
    "winding_control_fields",
    "winding_rating_fields",
];

pub(super) fn record<T: Metadata>(
    doc: &mut Value,
    id: i64,
    value: &T,
    fields: &[&str],
) -> Result<()> {
    let mut extra = serde_json::Map::new();
    for &key in fields {
        let v = value.record_field(key).map_err(|e| error(e.to_string()))?;
        // A native name takes precedence. Explicit null records an absent
        // name or uid, including when Sienna requires a generated name.
        if (key == "name" && !v.is_null())
            || (matches!(key, "area_type" | "section_count") && v.is_null())
            || v.as_object().is_some_and(serde_json::Map::is_empty)
            || v.as_array().is_some_and(Vec::is_empty)
        {
            continue;
        }
        extra.insert(key.into(), v);
    }
    if !extra.is_empty() {
        doc["ext"][id.to_string()][KEY] = Value::Object(extra);
    }
    Ok(())
}

pub(super) fn restore<T: Metadata>(
    root: &Value,
    row: &Value,
    value: &mut T,
    fields: &[&str],
) -> Result<()> {
    let id = integer(row, "id")?;
    let Some(extra) = root["ext"][id.to_string()][KEY].as_object() else {
        return Ok(());
    };
    for key in fields {
        if let Some(v) = extra.get(*key) {
            if *key == "name" && !v.is_null() {
                return Err(error("ext must not override a native Sienna name"));
            }
            value
                .restore_field(key, v.clone())
                .map_err(|e| error(format!("invalid PowerIO metadata on component {id}: {e}")))?;
        }
    }
    Ok(())
}

// Project only the requested fields in both directions. Use the same
// nonfinite codec as the network so unbounded ratings survive in ext.
pub(super) trait Metadata {
    fn record_field(&self, key: &str) -> serde_json::Result<Value>;
    fn restore_field(&mut self, key: &str, value: Value) -> serde_json::Result<()>;
}
macro_rules! fields {
    ($ty:ty, $($field:ident),+ $(,)?) => {
        impl Metadata for $ty {
            fn record_field(&self, key: &str) -> serde_json::Result<Value> {
                match key {
                    $(stringify!($field) => self.$field.serialize(NonFiniteSer(serde_json::value::Serializer)),)+
                    _ => unreachable!("extension field is not in the allowlist"),
                }
            }
            fn restore_field(&mut self, key: &str, value: Value) -> serde_json::Result<()> {
                match key {
                    $(stringify!($field) => self.$field = Deserialize::deserialize(NonFiniteDe(value))?,)+
                    _ => unreachable!("extension field is not in the allowlist"),
                }
                Ok(())
            }
        }
    };
}
fields!(Bus, uid, name, extras);
fields!(Branch, uid, name, extras, rating_sets, angmin, angmax);
fields!(Load, uid, extras);
fields!(Shunt, uid, extras, section_count, control);
fields!(Storage, uid);
fields!(Transformer3W, uid, name, extras);
fields!(Area, number, uid, name, slack_bus, tolerance, area_type);
fields!(Hvdc, uid, cost, vf, vt, qf, qt, pt);
impl Metadata for Generator {
    fn record_field(&self, key: &str) -> serde_json::Result<Value> {
        let ser = NonFiniteSer(serde_json::value::Serializer);
        match key {
            "uid" => self.uid.serialize(ser),
            "vg" => self.vg.serialize(ser),
            "caps" => caps_serde::serialize(&self.caps, ser),
            _ => unreachable!("extension field is not in the allowlist"),
        }
    }

    fn restore_field(&mut self, key: &str, value: Value) -> serde_json::Result<()> {
        match key {
            "uid" => self.uid = serde_json::from_value(value)?,
            "vg" => self.vg = serde_json::from_value(value)?,
            "voltage_regulation_on" => self.voltage_regulation_on = serde_json::from_value(value)?,
            "regulated_bus" => self.regulated_bus = serde_json::from_value(value)?,
            "caps" => self.caps = caps_serde::deserialize(value)?,
            _ => unreachable!("extension field is not in the allowlist"),
        }
        Ok(())
    }
}

pub(super) fn record_branch_solution(
    doc: &mut Value,
    id: i64,
    branch: &Branch,
    warnings: &mut super::Diagnostics,
) {
    if let Some(solution) = &branch.solution {
        doc["ext"][id.to_string()][KEY]["to_terminal_power"] =
            serde_json::json!({"active":solution.pt, "reactive":solution.qt});
        warnings.push(&super::codes::EMIT_SIENNA.field_dropped, "branch receiving-terminal results are retained in ext; native fields carry sending-terminal results");
    }
}

pub(super) fn restore_branch_solution(
    root: &Value,
    row: &Value,
    branch: &mut Branch,
    warnings: &mut super::Diagnostics,
) -> Result<()> {
    let id = integer(row, "id")?;
    if root["ext"][id.to_string()][KEY]["branch_flow_absent"] == true
        && row["active_power_flow"] == 0.0
        && row["reactive_power_flow"] == 0.0
    {
        return Ok(());
    }
    if let Some(power) = root["ext"][id.to_string()][KEY].get("to_terminal_power") {
        let scale = super::power_scale(row)?;
        branch.solution = Some(crate::network::BranchSolution {
            pf: super::number(row, "active_power_flow")? * scale,
            qf: super::number(row, "reactive_power_flow")? * scale,
            pt: super::number(power, "active")?,
            qt: super::number(power, "reactive")?,
        });
    } else if row.get("active_power_flow").is_some() || row.get("reactive_power_flow").is_some() {
        super::retained(
            warnings,
            "branch sending-terminal results are retained without a complete two-terminal solution",
        );
    }
    Ok(())
}

//! The source bytes handle replay. For an edit keep the same JSON paths as
//! historical full documents, omitting only fields the writer can rebuild.
//! IDs, references, names, unit bases and ext still drive identity and merging.
//! The native adapter also needs row order, UUIDs, bus numbers and type names.
use super::{BTreeSet, Value, generators, metadata};
use serde_json::Map;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Bus,
    Line,
    Circuit,
    Load,
    Zip,
    Condenser,
    Dispatch,
    Generator,
    Other,
}

impl Kind {
    pub(super) fn of(kind: &str) -> Self {
        match kind {
            "ACBus" => Self::Bus,
            "Line" => Self::Line,
            "TransformerCircuit" => Self::Circuit,
            "PowerLoad" => Self::Load,
            "StandardLoad" => Self::Zip,
            "SynchronousCondenser" => Self::Condenser,
            "ThermalStandard" | "ThermalMultiStart" | "HydroDispatch" => Self::Dispatch,
            _ if generators::KNOWN.contains(&kind) => Self::Generator,
            _ => Self::Other,
        }
    }

    /// Unconditional writer fields. Generator type selection and cost reuse
    /// still need fuel, prime mover, power factor and the entire cost record.
    /// Keep availability on transformer circuits to match secondary shunts.
    pub(super) fn regenerated(self) -> &'static [&'static str] {
        match self {
            Self::Bus => &[
                "available",
                "bustype",
                "base_voltage",
                "angle",
                "magnitude",
                "voltage_limits",
            ],
            Self::Line => &[
                "available",
                "r",
                "x",
                "b",
                "g",
                "rating",
                "angle_limits",
                "parameter_units",
            ],
            Self::Circuit => &["r", "x", "tap", "alpha", "rating", "parameter_units"],
            Self::Load => &["available", "active_power", "reactive_power"],
            Self::Zip => &[
                "available",
                "constant_active_power",
                "constant_reactive_power",
                "current_active_power",
                "current_reactive_power",
                "impedance_active_power",
                "impedance_reactive_power",
            ],
            Self::Condenser => &["active_power_losses", "reactive_power"],
            Self::Dispatch => &["active_power", "reactive_power", "active_power_limits"],
            Self::Generator => &["active_power", "reactive_power"],
            Self::Other => &[],
        }
    }

    fn maxima(self) -> &'static [&'static str] {
        match self {
            Self::Load => &["max_active_power", "max_reactive_power"],
            Self::Zip => &[
                "max_constant_active_power",
                "max_constant_reactive_power",
                "max_current_active_power",
                "max_current_reactive_power",
                "max_impedance_active_power",
                "max_impedance_reactive_power",
            ],
            _ => &[],
        }
    }

    // A maximum equal to demand is the writer's default. A distinct maximum
    // survives compaction and needs rebasing when merged into a fresh row.
    pub(super) fn independent_maximum(self, key: &str, row: &Map<String, Value>) -> bool {
        self.maxima().contains(&key)
            && row.get(key).is_some_and(Value::is_number)
            && !mirrors_demand(key, row)
    }

    fn compact(self, row: &mut Map<String, Value>, absent_flow: bool) {
        // Availability can override the source type. For PV/REF buses the
        // native magnitude and the restored bus voltage can also differ.
        let bus_type = row.get("bustype").and_then(Value::as_str);
        if self == Self::Bus
            && (row.get("available").is_some_and(|v| v != true)
                || !matches!(bus_type, Some("PQ" | "PV" | "REF")))
        {
            return;
        }
        let keep_setpoint = self == Self::Bus && bus_type != Some("PQ");
        // A partial terminal flow is not a branch solution. Keep it unless
        // both values are explicitly marked as generated zero placeholders.
        if absent_flow
            && row.get("active_power_flow").is_some_and(|v| v == 0.0)
            && row.get("reactive_power_flow").is_some_and(|v| v == 0.0)
        {
            row.remove("active_power_flow");
            row.remove("reactive_power_flow");
        }
        for &maximum in self.maxima() {
            if mirrors_demand(maximum, row) {
                row.remove(maximum);
            }
        }
        for &key in self.regenerated() {
            let Some(value) = row.get(key) else { continue };
            // Preserve extra nested fields and noncanonical spellings like SLACK.
            let owned = match key {
                "b" | "g" => pair(value, "from", "to"),
                "voltage_limits" | "angle_limits" | "active_power_limits" => {
                    pair(value, "min", "max")
                }
                "bustype" => true,
                "magnitude" if keep_setpoint => false,
                "available" => value.is_boolean(),
                "parameter_units" => value == "COMPONENT_BASE",
                _ => value.is_number(),
            };
            if owned {
                row.remove(key);
            }
        }
    }
}

fn mirrors_demand(maximum: &str, row: &Map<String, Value>) -> bool {
    let demand = maximum.strip_prefix("max_").expect("load maximum");
    let value = row.get(maximum).and_then(Value::as_f64);
    value.is_some() && value == row.get(demand).and_then(Value::as_f64)
}

fn pair(value: &Value, left: &str, right: &str) -> bool {
    value
        .as_object()
        .is_some_and(|o| o.len() == 2 && value[left].is_number() && value[right].is_number())
}

pub(in crate::format) fn sienna(doc: &mut Value) {
    // The reader has already validated the tables and their component IDs.
    let mut components = doc["components"].take();
    // Three-winding stars are folded into a transformer. Their bus defaults
    // and individual leg fields cannot all be recovered from its typed value.
    let folded: BTreeSet<_> = components["ThreeWindingTransformer"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|r| {
            [
                "star_bus",
                "primary_circuit",
                "secondary_circuit",
                "tertiary_circuit",
            ]
            .map(|k| r[k].as_i64())
        })
        .flatten()
        .collect();
    for (name, rows) in components.as_object_mut().expect("validated components") {
        let kind = Kind::of(name);
        if kind == Kind::Other {
            continue;
        }
        for row in rows.as_array_mut().expect("validated table") {
            let id = row["id"].as_i64().expect("validated id");
            if folded.contains(&id) {
                continue;
            }
            let absent = kind == Kind::Line && metadata::ext(doc, id)["branch_flow_absent"] == true;
            kind.compact(row.as_object_mut().expect("validated row"), absent);
        }
    }
    doc["components"] = components;
}

pub(in crate::format) fn powersystems(doc: &mut Value) {
    let rows = doc["data"]["components"]
        .as_array_mut()
        .expect("validated components");
    let stars: BTreeSet<_> = rows
        .iter()
        .filter_map(|r| r["star_bus"]["value"].as_str().map(str::to_owned))
        .collect();
    for row in rows {
        let name = row["__metadata__"]["type"]
            .as_str()
            .expect("validated type");
        let kind = match name {
            "MonitoredLine" => Kind::Line,
            name => Kind::of(name),
        };
        if (kind == Kind::Other && name != "Arc")
            || (kind == Kind::Bus
                && row["internal"]["uuid"]["value"]
                    .as_str()
                    .is_some_and(|id| stars.contains(id)))
        {
            continue;
        }
        let absent = kind == Kind::Line && row["ext"][metadata::KEY]["branch_flow_absent"] == true;
        // Keep native UUID and type wrappers, including any nonstandard fields.
        if let Some(meta) = row.get_mut("__metadata__").and_then(Value::as_object_mut)
            && meta.get("module").is_some_and(|v| v == "PowerSystems")
        {
            meta.remove("module");
        }
        if let Some(internal) = row.get_mut("internal").and_then(Value::as_object_mut) {
            for key in ["units_info", "ext"] {
                if internal.get(key).is_some_and(Value::is_null) {
                    internal.remove(key);
                }
            }
        }
        kind.compact(row.as_object_mut().expect("validated row"), absent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keep_fields_that_do_not_survive_the_electrical_projection() {
        let mut doc = json!({"components":{
            "ACBus":[
                {"id":1,"bustype":"PV","available":false},
                {"id":2,"bustype":"ISOLATED","available":true},
                {"id":3,"bustype":"PQ","base_voltage":42.0},
                {"id":4,"bustype":"REF","magnitude":1.02,"available":true},
                {"id":5,"bustype":"SLACK","voltage_limits":{"min":0.9,"max":1.1,"vendor":42}}
            ],
            "ThreeWindingTransformer":[{"id":6,"star_bus":3,"primary_circuit":7}],
            "TransformerCircuit":[{"id":7,"x":0.1}],
            "Line":[{"id":8,"active_power_flow":0.0,"b":{"from":0,"to":0,"vendor":"test"}}],
            "Unknown":[{"id":9,"active_power":10.0}]
        }});
        let original = doc.clone();
        sienna(&mut doc);
        let buses = &doc["components"]["ACBus"];
        for index in [0, 1, 2, 4] {
            assert_eq!(buses[index], original["components"]["ACBus"][index]);
        }
        assert_eq!(buses[3], json!({"id":4,"magnitude":1.02}));
        for kind in ["TransformerCircuit", "Line", "Unknown"] {
            assert_eq!(doc["components"][kind], original["components"][kind]);
        }
    }

    #[test]
    fn keep_native_star_and_unknown_wrapper_fields() {
        let mut doc = json!({"data":{"components":[
            {"__metadata__":{"type":"Transformer3W"},"star_bus":{"value":"star"}},
            {"__metadata__":{"type":"ACBus","module":"PowerSystems"},
             "internal":{"uuid":{"value":"star"}},"base_voltage":24.0,"bustype":"PQ"},
            {"__metadata__":{"type":"ACBus","module":"Vendor"},
             "internal":{"uuid":{"value":"bus"},"ext":{"tag":1},"units_info":null},
             "base_voltage":138.0,"bustype":"PQ"}
        ]}});
        let original = doc.clone();
        powersystems(&mut doc);
        let rows = &doc["data"]["components"];
        assert_eq!(rows[1], original["data"]["components"][1]);
        assert_eq!(
            rows[2],
            json!({"__metadata__":{"type":"ACBus","module":"Vendor"},
            "internal":{"uuid":{"value":"bus"},"ext":{"tag":1}}})
        );
    }
}

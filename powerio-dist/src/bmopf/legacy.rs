//! Normalize historical spellings in the owned JSON after the source checks
//! have seen conflicting keys and before decoding the electrical tables.
//! The original bytes, schema declaration and replay policy stay untouched.
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

type Object = Map<String, Value>;
type Counts = BTreeMap<&'static str, usize>;

/// Top-level rows precede supplemental rows, even when the latter sort first.
/// Keep their boundaries so duplicate findings stay in source traversal order.
#[derive(Default)]
pub(super) struct Devices {
    pub(super) supplemental: Object,
    pub(super) duplicates: BTreeSet<String>,
    pub(super) supplemental_duplicates: BTreeSet<String>,
}

pub(super) struct Tables {
    pub(super) ibr: Devices,
    pub(super) profiles: Devices,
    pub(super) transformer_overlay: bool,
    pub(super) retained: Object,
}

fn rename(row: &mut Object, old: &str, current: &str) -> bool {
    if let Some(value) = row.remove(old) {
        row.entry(current).or_insert(value);
        true
    } else {
        false
    }
}

fn records(table: Option<&mut Value>) -> impl Iterator<Item = &mut Object> {
    table
        .and_then(Value::as_object_mut)
        .into_iter()
        .flat_map(Object::values_mut)
        .filter_map(Value::as_object_mut)
}

fn devices(doc: &mut Object, extras: &mut Object, class: &str, counts: &mut Counts) -> Devices {
    let mut tables = Devices::default();
    if extras.get(class).is_some_and(Value::is_object)
        && let Some(Value::Object(rows)) = extras.remove(class)
    {
        tables.supplemental = rows;
    }
    let mut taken = BTreeSet::new();
    for (rows, duplicates) in [
        (
            doc.get_mut(class).and_then(Value::as_object_mut),
            &mut tables.duplicates,
        ),
        (
            Some(&mut tables.supplemental),
            &mut tables.supplemental_duplicates,
        ),
    ] {
        for (name, value) in rows.into_iter().flatten() {
            let Value::Object(row) = value else { continue };
            if !taken.insert(name.to_ascii_lowercase()) {
                duplicates.insert(name.clone());
                continue;
            }
            if class == "ibr" {
                if rename(row, "cost", "energy_cost_rate") {
                    *counts.entry("ibr.cost").or_default() += 1;
                }
                if row.get("prime_mover").is_some_and(|v| v == "DSTATCOM") {
                    row.insert("prime_mover".into(), "STATCOM".into());
                    *counts.entry("ibr.prime_mover DSTATCOM").or_default() += 1;
                }
            } else {
                for (kind, unit) in [("volt_var", "q_unit"), ("volt_watt", "p_unit")] {
                    if let Some(value) = row.get_mut(kind).and_then(|control| control.get_mut(unit))
                        && value.as_str() == Some("VA_FRACTION")
                    {
                        *value = "PU".into();
                        *counts.entry("control_profile VA_FRACTION").or_default() += 1;
                    }
                }
            }
        }
    }
    tables
}

pub(super) fn normalize(doc: &mut Object, counts: &mut Counts) -> Tables {
    let mut extras = doc
        .get_mut("extras")
        .and_then(Value::as_object_mut)
        .map(std::mem::take)
        .unwrap_or_default();
    let ibr = devices(doc, &mut extras, "ibr", counts);
    let profiles = devices(doc, &mut extras, "control_profile", counts);
    let transformer_overlay = if extras.get("transformer").is_some_and(Value::is_object)
        && let Some(Value::Object(overlay)) = extras.remove("transformer")
        && !overlay.is_empty()
    {
        merge_transformers(doc, overlay);
        true
    } else {
        false
    };

    // Unlike transformer overflow, the source overlay is also retained
    // verbatim for fresh writes. Copy only fields missing from a known row.
    if let (Some(Value::Object(sources)), Some(Value::Object(overlay))) =
        (doc.get_mut("voltage_source"), extras.get("voltage_source"))
    {
        for (name, value) in overlay {
            if let (Some(Value::Object(row)), Value::Object(fields)) =
                (sources.get_mut(name), value)
            {
                for (key, field) in fields {
                    if key != "geo" && !row.contains_key(key) {
                        row.insert(key.clone(), field.clone());
                    }
                }
            }
        }
    }
    // The geometry reader consumes only these two keys. Move all other
    // source-only fields into the model, including any orphan source data.
    if let Some(Value::Object(geometry)) = doc.get_mut("extras") {
        for key in ["powerio_geo", "geojson"] {
            if let Some(value) = extras.remove(key) {
                geometry.insert(key.into(), value);
            }
        }
    }
    for row in records(doc.get_mut("voltage_source")) {
        if rename(row, "cost", "energy_cost_rate") {
            *counts.entry("voltage_source.cost").or_default() += 1;
        }
    }
    for row in records(doc.get_mut("generator")) {
        rename(row, "cost", "energy_cost_rate");
    }
    for row in records(doc.get_mut("bus")) {
        for (old, current) in [
            ("v_min", "vpg_min"),
            ("v_max", "vpg_max"),
            ("vn_max", "vng_max"),
        ] {
            if rename(row, old, current) {
                *counts.entry(old).or_default() += 1;
            }
        }
    }
    if let Some(Value::Object(groups)) = doc.get_mut("transformer") {
        for (kind, group) in groups {
            for row in records(Some(group)) {
                transformer(kind, row, counts);
            }
        }
    }
    Tables {
        ibr,
        profiles,
        transformer_overlay,
        retained: extras,
    }
}

/// Whole records appeared in the overflow table only for the three
/// subtypes below. Other rows can only supplement a declared transformer.
fn merge_transformers(doc: &mut Object, overlay: Object) {
    let groups = doc
        .entry("transformer")
        .or_insert_with(|| Value::Object(Object::new()));
    if !groups.is_object() {
        *groups = Value::Object(Object::new());
    }
    let groups = groups.as_object_mut().expect("transformer groups");
    for (kind, names) in overlay {
        let Value::Object(names) = names else {
            continue;
        };
        let whole = matches!(
            kind.as_str(),
            "n_winding" | "single_phase_autotransformer" | "open_delta_regulator"
        );
        if !whole && !groups.contains_key(&kind) {
            continue;
        }
        let Value::Object(rows) = groups
            .entry(kind)
            .or_insert_with(|| Value::Object(Object::new()))
        else {
            continue;
        };
        for (name, fields) in names {
            if !whole && !rows.contains_key(&name) {
                continue;
            }
            let Value::Object(fields) = fields else {
                continue;
            };
            let Value::Object(target) = rows
                .entry(name)
                .or_insert_with(|| Value::Object(Object::new()))
            else {
                continue;
            };
            for (key, value) in fields {
                // Only declared component locations were part of the document geometry.
                if key != "geo" {
                    target.entry(key).or_insert(value);
                }
            }
        }
    }
}

fn transformer(kind: &str, row: &mut Object, counts: &mut Counts) {
    match kind {
        "n_winding" => {
            if let Some(Value::Array(windings)) = row.get_mut("windings") {
                for winding in windings.iter_mut().filter_map(Value::as_object_mut) {
                    rename(winding, "v_ref", "v_nom");
                }
            }
        }
        "single_phase_autotransformer" | "open_delta_regulator" => {
            for (old, current) in [
                ("tap_ratio", "voltage_ratio"),
                ("tap_ratio_min", "voltage_ratio_min"),
                ("tap_ratio_max", "voltage_ratio_max"),
            ] {
                let has_current = row.contains_key(current);
                if rename(row, old, current) && !has_current {
                    *counts.entry("regulator tap_ratio").or_default() += 1;
                }
                // Historical time-series references took the opposite precedence.
                if let Some(Value::Object(refs)) = row.get_mut("time_series")
                    && let Some(value) = refs.remove(old)
                {
                    refs.insert(current.into(), value);
                    *counts.entry("regulator tap_ratio").or_default() += 1;
                }
            }
        }
        _ => {
            for (old, current) in [
                ("tap", "tap_ratio"),
                ("tap_min", "tap_ratio_min"),
                ("tap_max", "tap_ratio_max"),
                ("v_ref_from", "v_nom_from"),
                ("v_ref_to", "v_nom_to"),
            ] {
                rename(row, old, current);
            }
        }
    }
}

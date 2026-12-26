//! A text-only reader for the numeric GasModels MATGAS profile.

use super::{CompressorReverse, Equipment, GasCase, Link, Node, Receipt, Withdrawal};
use powerio_core::{Diagnostic, Error, FormatId, IntoSource, PioModule};
use std::collections::BTreeMap;

const SOURCE_LIMIT: usize = 8 * 1024 * 1024;

use crate::diagnostics::codes::{
    MATGAS_BOUND, MATGAS_DEVICE, MATGAS_INVALID, MATGAS_OMITTED, MATGAS_PRESSURE, MATGAS_PRICE,
    MATGAS_UNSUPPORTED,
};

fn bad(message: impl Into<String>) -> Error {
    Error::new(&MATGAS_INVALID, message)
}

#[derive(Default)]
struct Tables<'a> {
    headers: BTreeMap<&'a str, Vec<&'a str>>,
    fields: BTreeMap<&'a str, &'a str>,
    rows: BTreeMap<&'a str, Vec<Vec<&'a str>>>,
}

fn tokens(text: &str) -> Result<Vec<&str>, Error> {
    let data = text.as_bytes();
    let mut cursor = 0;
    let mut result = Vec::new();
    while cursor < data.len() {
        let start = cursor;
        let byte = data[cursor];
        cursor += 1;
        if data[start..].starts_with(b"...") || byte == b'%' {
            while cursor < data.len() && data[cursor] != b'\n' {
                cursor += 1;
            }
            if text[start..cursor].starts_with("%column_names%") {
                result.push(&text[start..cursor]);
            }
            if byte == b'.' && cursor < data.len() {
                cursor += 1;
            }
            continue;
        }
        match byte {
            b' ' | b'\t' | b'\r' | b',' => continue,
            b'\n' | b';' | b'[' | b']' | b'=' => {}
            b'\'' => loop {
                let Some(offset) = data[cursor..]
                    .iter()
                    .position(|&b| matches!(b, b'\'' | b'\n'))
                else {
                    return Err(bad("unterminated MATGAS string"));
                };
                cursor += offset + 1;
                if data[cursor - 1] == b'\n' {
                    return Err(bad("unterminated MATGAS string"));
                }
                if data.get(cursor) != Some(&b'\'') {
                    break;
                }
                cursor += 1;
            },
            _ => {
                while cursor < data.len() && !b" \t\r\n,;[]= %'".contains(&data[cursor]) {
                    cursor += 1;
                }
            }
        }
        result.push(&text[start..cursor]);
    }
    Ok(result)
}

fn separator(s: &str) -> bool {
    matches!(s, "\n" | ";")
}

// The field order is the projected prefix of GasModels' standard tables.
fn projected_columns(name: &str) -> Option<(usize, &'static str)> {
    Some(match name {
        "junction" => (6, "id p_min p_max p_nominal junction_type status"),
        "pipe" => (
            9,
            "id fr_junction to_junction diameter length friction_factor p_min p_max status is_bidirectional",
        ),
        "compressor" => (
            13,
            "id fr_junction to_junction c_ratio_min c_ratio_max power_max flow_min flow_max inlet_p_min inlet_p_max outlet_p_min outlet_p_max status operating_cost directionality",
        ),
        "regulator" => (
            8,
            "id fr_junction to_junction reduction_factor_min reduction_factor_max flow_min flow_max status directionality",
        ),
        "valve" => (4, "id fr_junction to_junction status"),
        "short_pipe" => (4, "id fr_junction to_junction status is_bidirectional"),
        "receipt" => (
            7,
            "id junction_id injection_min injection_max injection_nominal is_dispatchable status offer_price",
        ),
        "delivery" => (
            7,
            "id junction_id withdrawal_min withdrawal_max withdrawal_nominal is_dispatchable status bid_price",
        ),
        "transfer" => (
            7,
            "id junction_id withdrawal_min withdrawal_max withdrawal_nominal is_dispatchable status bid_price offer_price",
        ),
        _ => return None,
    })
}

fn check_header(name: &str, names: &[&str], rows: &mut [Vec<&str>]) -> Result<(), Error> {
    let Some((required, columns)) = projected_columns(name) else {
        return Ok(());
    };
    let fields: Vec<_> = columns.split_whitespace().collect();
    let indices: Vec<_> = fields
        .iter()
        .map(|field| names.iter().position(|n| n == field))
        .collect();
    if indices[..required]
        .iter()
        .copied()
        .ne((0..required).map(Some))
        || !indices.iter().flatten().is_sorted()
    {
        return Err(bad(format!(
            "mgc.{name}: expected canonical columns starting with {}",
            fields[..required].join(" ")
        )));
    }
    for row in rows {
        if row.len() != names.len() {
            return Err(bad(format!(
                "mgc.{name} row {}: header and row have different column counts",
                row[0]
            )));
        }
        let width = indices.iter().rposition(Option::is_some).unwrap_or(0) + 1;
        *row = indices[..width]
            .iter()
            .map(|i| i.map_or("", |i| row[i]))
            .collect();
    }
    Ok(())
}

impl<'a> Tables<'a> {
    fn parse(data: &'a str) -> Result<Self, Error> {
        let mut tables = Self::default();
        let tokens = tokens(data)?;
        let mut next = tokens.into_iter().peekable();
        let mut header = None;
        while let Some(token) = next.next() {
            if let Some(names) = token.strip_prefix("%column_names%") {
                let names: Vec<_> = names.split_whitespace().collect();
                let unique: std::collections::BTreeSet<_> = names.iter().collect();
                if names.is_empty()
                    || unique.len() != names.len()
                    || header.replace(names).is_some()
                {
                    return Err(bad("empty, duplicate or unassigned MATGAS column names"));
                }
                continue;
            }
            if separator(token) || token == "end" {
                continue;
            }
            if token == "function" {
                while next.next_if(|t| *t != "\n").is_some() {}
                continue;
            }
            let name = token
                .strip_prefix("mgc.")
                .ok_or_else(|| bad(format!("expected mgc assignment, found {token}")))?;
            if name.is_empty()
                || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || next.next() != Some("=")
                || tables.fields.contains_key(name)
                || tables.rows.contains_key(name)
            {
                return Err(bad(format!(
                    "invalid or duplicate MATGAS assignment {token}"
                )));
            }
            match next.next() {
                Some("[") => {
                    let mut rows = Vec::new();
                    let mut row = Vec::new();
                    loop {
                        let value = next
                            .next()
                            .ok_or_else(|| bad(format!("unclosed matrix {name}")))?;
                        if separator(value) || value == "]" {
                            if !row.is_empty() {
                                rows.push(std::mem::take(&mut row));
                            }
                            if value == "]" {
                                break;
                            }
                        } else if matches!(value, "[" | "=") || value.starts_with("%column_names%")
                        {
                            return Err(bad(format!("unexpected expression in matrix {name}")));
                        } else {
                            row.push(value);
                        }
                    }
                    if let Some(names) = header.take() {
                        check_header(name, &names, &mut rows)?;
                        tables.headers.insert(name, names);
                    }
                    tables.rows.insert(name, rows);
                }
                Some(value) if !separator(value) && !matches!(value, "=" | "]") => {
                    if header.is_some() {
                        return Err(bad(format!("column names before scalar mgc.{name}")));
                    }
                    if next.peek().is_some_and(|t| !separator(t)) {
                        return Err(bad(format!("MATGAS scalar {name} is not a literal")));
                    }
                    tables.fields.insert(name, value.trim_matches('\''));
                }
                _ => return Err(bad(format!("missing MATGAS value {name}"))),
            }
        }
        if header.is_some() {
            return Err(bad("column header without a MATGAS table"));
        }
        Ok(tables)
    }
    fn rows(&self, key: &str) -> impl Iterator<Item = &[&str]> {
        self.rows.get(key).into_iter().flatten().map(Vec::as_slice)
    }
    fn scalar(&self, key: &str) -> Result<f64, Error> {
        self.fields
            .get(key)
            .and_then(|token| number(token))
            .ok_or_else(|| bad(format!("missing or invalid mgc.{key}")))
    }
}

fn number(token: &str) -> Option<f64> {
    token
        .replace(['d', 'D'], "e")
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
}

fn flag(table: &str, row: &[&str], index: usize, id: &str) -> Result<bool, Error> {
    match row.get(index).and_then(|token| number(token)) {
        Some(0.0) => Ok(false),
        Some(1.0) => Ok(true),
        _ => Err(field_error(table, id, index, "expected 0 or 1")),
    }
}

fn optional<'a>(row: &[&'a str], index: usize) -> Option<&'a str> {
    row.get(index).copied().filter(|s| !s.is_empty())
}

fn field_error(table: &str, row: &str, index: usize, problem: &str) -> Error {
    let column = index + 1;
    bad(format!("mgc.{table} row {row}, column {column}: {problem}"))
}

fn col(table: &str, row: &[&str], index: usize) -> Result<f64, Error> {
    row.get(index)
        .and_then(|token| number(token))
        .ok_or_else(|| field_error(table, row[0], index, "expected a finite number"))
}

struct Scales {
    pressure: f64,
    length: f64,
    diameter: f64,
    flow: f64,
    wave_speed_squared: f64,
}

impl Scales {
    fn new(t: &Tables<'_>) -> Result<Self, Error> {
        if !t
            .fields
            .get("units")
            .is_some_and(|s| s.eq_ignore_ascii_case("si"))
        {
            return Err(bad("expected mgc.units = 'si'"));
        }
        let per_unit = t
            .fields
            .get("is_per_unit")
            .or_else(|| t.fields.get("per_unit"))
            .copied();
        let (pressure, length, diameter, flow) = match per_unit {
            None | Some("0") => (1e-5, 1.0, 1.0, 1.0),
            Some("1") => (
                t.scalar("base_pressure")? / 1e5,
                t.scalar("base_length")?,
                if t.fields.contains_key("base_diameter") {
                    t.scalar("base_diameter")?
                } else {
                    1.0
                },
                t.scalar("base_flow")?,
            ),
            _ => return Err(bad("MATGAS per-unit flag must be 0 or 1")),
        };
        if [pressure, length, diameter, flow]
            .into_iter()
            .any(|v| v <= 0.0)
        {
            return Err(bad("MATGAS base quantities must be positive"));
        }
        let wave_speed_squared = if t.rows("pipe").next().is_none() {
            1.0
        } else if t.fields.contains_key("sound_speed") {
            let sound = t.scalar("sound_speed")?;
            if sound <= 0.0 {
                return Err(bad("MATGAS sound speed must be positive"));
            }
            sound * sound
        } else {
            let molar = if t.fields.contains_key("gas_molar_mass") {
                t.scalar("gas_molar_mass")?
            } else {
                0.02896 * t.scalar("gas_specific_gravity")?
            };
            let gas_constant = if t.fields.contains_key("R") {
                t.scalar("R")?
            } else {
                8.314
            };
            let temperature = t.scalar("temperature")?;
            if molar <= 0.0 || temperature <= 0.0 || gas_constant <= 0.0 {
                return Err(bad(
                    "sound-speed fallback requires positive R, temperature and molar mass",
                ));
            }
            gas_constant * temperature / molar
        };
        if !wave_speed_squared.is_finite() || wave_speed_squared <= 0.0 {
            return Err(bad("invalid gas sound-speed inputs"));
        }
        Ok(Self {
            pressure,
            length,
            diameter,
            flow,
            wave_speed_squared,
        })
    }
}

fn constrain_pressure(
    node: &mut Node,
    lower: f64,
    upper: f64,
    id: &str,
    findings: &mut Vec<Diagnostic>,
) -> Result<(), Error> {
    if upper == 0.0 && lower == 0.0 {
        return Ok(());
    }
    if lower < 0.0 || upper < 0.0 || (upper > 0.0 && lower > upper) {
        return Err(bad(format!(
            "{id}: invalid equipment pressure interval [{lower}, {upper}]"
        )));
    }
    let previous = (node.min_pressure, node.max_pressure);
    node.min_pressure = node.min_pressure.max(lower);
    if upper > 0.0 {
        node.max_pressure = node.max_pressure.min(upper);
    }
    let bounds = node.min_pressure..=node.max_pressure;
    if bounds.is_empty() || node.fixed_pressure.is_some_and(|p| !bounds.contains(&p)) {
        return Err(bad(format!(
            "{id}: conflicting equipment pressure limits at {}",
            node.id
        )));
    }
    if node.min_pressure > previous.0 || node.max_pressure < previous.1 {
        findings.push(Diagnostic::of(
            &MATGAS_PRESSURE,
            format!(
                "{id}: tightened junction {} from {previous:?} to [{}, {}] bar absolute",
                node.id, node.min_pressure, node.max_pressure
            ),
        ));
    }
    node.initial_pressure = node
        .initial_pressure
        .map(|p| p.clamp(node.min_pressure, node.max_pressure));
    Ok(())
}

type JunctionIds<'a> = BTreeMap<&'a str, Option<usize>>;

fn project_nodes<'a>(
    t: &'a Tables<'a>,
    u: &Scales,
    findings: &mut Vec<Diagnostic>,
) -> Result<(Vec<Node>, JunctionIds<'a>), Error> {
    let mut nodes = Vec::new();
    let mut junctions = BTreeMap::new();
    for row in t.rows("junction") {
        let id = row[0];
        let index = flag("junction", row, 5, row[0])?.then_some(nodes.len());
        if junctions.insert(id, index).is_some() {
            return Err(bad(format!("duplicate junction {id}")));
        }
        if index.is_none() {
            continue;
        }
        let min = col("junction", row, 1)? * u.pressure;
        let max = col("junction", row, 2)? * u.pressure;
        if min <= 0.0 || min > max {
            return Err(bad(format!(
                "invalid positive pressure range at junction {id}"
            )));
        }
        let initial = col("junction", row, 3)? * u.pressure;
        let fixed = matches!(col("junction", row, 4)?, 1.0);
        if !(min..=max).contains(&initial) {
            if fixed {
                return Err(bad(format!(
                    "junction:{id}: fixed nominal pressure {initial} outside [{min}, {max}]"
                )));
            }
            findings.push(Diagnostic::of(&MATGAS_PRESSURE,format!("junction:{id}: clamped nominal pressure {initial} to [{min}, {max}] bar absolute")));
        }
        nodes.push(Node {
            id: id.into(),
            min_pressure: min,
            max_pressure: max,
            initial_pressure: Some(initial.clamp(min, max)),
            fixed_pressure: fixed.then_some(initial),
            withdrawal: 0.0,
        });
    }
    Ok((nodes, junctions))
}

fn project_terminals(
    t: &Tables<'_>,
    u: &Scales,
    case: &mut GasCase,
    junctions: &JunctionIds<'_>,
) -> Result<(), Error> {
    for kind in ["receipt", "delivery", "transfer"] {
        for row in t.rows(kind) {
            if !flag(kind, row, 6, row[0])? {
                continue;
            }
            let id = format!("{kind}:{}", row[0]);
            let index = junction_index(junctions, kind, row, 1)?
                .ok_or_else(|| bad(format!("{id}: inactive junction")))?;
            let node = case.nodes[index].id.clone();
            let min_flow = col(kind, row, 2)? * u.flow;
            let max_flow = col(kind, row, 3)? * u.flow;
            let nomination = col(kind, row, 4)? * u.flow;
            let dispatchable = flag(kind, row, 5, row[0])?;
            // GasModels scales bid and offer inversely to mass flow.
            let price = |i| {
                optional(row, i)
                    .map(|_| col(kind, row, i).map(|p| p / u.flow))
                    .transpose()
            };
            if kind == "receipt" {
                case.receipts.push(Receipt {
                    id,
                    node,
                    min_flow,
                    max_flow,
                    nomination,
                    dispatchable,
                    balancing: false,
                    cost_per_kg: price(7)?,
                });
            } else {
                let transfer = kind == "transfer";
                let terminal = Withdrawal {
                    id,
                    node,
                    min_flow,
                    max_flow,
                    nomination,
                    dispatchable,
                    bid_per_kg: price(7)?,
                    offer_per_kg: if transfer { price(8)? } else { None },
                };
                if transfer {
                    case.transfers.push(terminal);
                } else {
                    case.deliveries.push(terminal);
                }
            }
        }
    }
    Ok(())
}

fn junction_index(
    ids: &JunctionIds<'_>,
    table: &str,
    row: &[&str],
    index: usize,
) -> Result<Option<usize>, Error> {
    row.get(index)
        .and_then(|id| ids.get(id))
        .copied()
        .ok_or_else(|| field_error(table, row[0], index, "unknown junction"))
}

/// GasModels appends extension rows to the parent matrix by row position,
/// including its inactive rows. Column names determine which bound is present.
fn pipe_bounds(
    t: &Tables<'_>,
    index: usize,
    u: &Scales,
    id: &str,
) -> Result<(Option<f64>, Option<f64>), Error> {
    let mut lower = None;
    let mut upper = None;
    let mut direction = 0.0;
    if let Some(rows) = t.rows.get("pipe_data") {
        let names = t
            .headers
            .get("pipe_data")
            .ok_or_else(|| bad("mgc.pipe_data requires %column_names%"))?;
        let row = &rows[index];
        if row.len() != names.len() {
            return Err(bad(format!("{id}: pipe_data column count mismatch")));
        }
        for (i, &name) in names.iter().enumerate() {
            let value = || {
                number(row[i])
                    .ok_or_else(|| field_error("pipe_data", id, i, "expected a finite number"))
            };
            match name {
                "flow_min" => lower = Some(value()? * u.flow),
                "flow_max" => upper = Some(value()? * u.flow),
                "flow_direction" => direction = value()?,
                _ => return Err(bad(format!("{id}: unsupported pipe_data column {name}"))),
            }
        }
    }
    match direction {
        -1.0 => upper = Some(upper.unwrap_or(0.0).min(0.0)),
        1.0 => lower = Some(lower.unwrap_or(0.0).max(0.0)),
        0.0 => {}
        _ => {
            return Err(bad(format!(
                "{id}: invalid pipe_data flow_direction {direction}"
            )));
        }
    }
    Ok((lower, upper))
}

fn check_omissions(t: &Tables<'_>, findings: &mut Vec<Diagnostic>) -> Result<(), Error> {
    if t.rows
        .get("pipe_data")
        .is_some_and(|extension| extension.len() != t.rows("pipe").count())
    {
        return Err(bad(
            "mgc.pipe_data must have one row per pipe, in source order",
        ));
    }
    let mut omitted = Vec::new();
    for (&table, rows) in &t.rows {
        let status = match table {
            "pipe" | "pipe_data" | "junction" | "receipt" | "delivery" | "transfer"
            | "short_pipe" | "valve" | "compressor" | "regulator" => continue,
            "resistor" => 5,
            "ne_pipe" => 8,
            "ne_compressor" => 12,
            "storage" => 11,
            _ => {
                if !rows.is_empty() {
                    findings.push(Diagnostic::of(
                        &MATGAS_OMITTED,
                        format!("mgc.{table}: {} rows retained only in source", rows.len()),
                    ));
                }
                continue;
            }
        };
        let (id_col, status_col) = if let Some(names) = t.headers.get(table) {
            let named = |field| {
                names
                    .iter()
                    .position(|&n| n == field)
                    .ok_or_else(|| bad(format!("mgc.{table}: missing named {field} column")))
            };
            (named("id")?, named("status")?)
        } else {
            (0, status)
        };
        for row in rows {
            let id = row
                .get(id_col)
                .ok_or_else(|| bad(format!("mgc.{table}: missing ID")))?;
            if flag(table, row, status_col, id)? {
                omitted.push(format!("{table}:{id}"));
            }
        }
    }
    if !omitted.is_empty() {
        return Err(Error::new(
            &MATGAS_UNSUPPORTED,
            format!(
                "active equipment outside the fixed-topology gas profile: {}",
                omitted.join(", ")
            ),
        ));
    }
    if let Some((table, _)) = t.rows.iter().find(|(table, rows)| {
        table.ends_with("_data") && **table != "pipe_data" && !rows.is_empty()
    }) {
        return Err(bad(format!(
            "mgc.{table}: unsupported extension may change network constraints"
        )));
    }
    Ok(())
}

fn pipe_equipment(row: &[&str], u: &Scales) -> Result<Equipment, Error> {
    let diameter = col("pipe", row, 3)? * u.diameter;
    let length = col("pipe", row, 4)? * u.length;
    let friction = col("pipe", row, 5)?;
    if diameter <= 0.0 || length < 0.0 || friction < 0.0 {
        let id = row[0];
        return Err(bad(format!("mgc.pipe row {id}: invalid geometry")));
    }
    let resistance = 16.0 * u.wave_speed_squared * friction * length
        / (std::f64::consts::PI.powi(2) * diameter.powi(5) * 1e10);
    Ok(if length == 0.0 || friction == 0.0 {
        Equipment::EqualPressure
    } else {
        Equipment::Pipe { resistance }
    })
}

fn compressor(
    row: &[&str],
    u: &Scales,
    id: &str,
    findings: &mut Vec<Diagnostic>,
) -> Result<(f64, f64, Equipment), Error> {
    let mut min = col("compressor", row, 6)? * u.flow;
    let max = col("compressor", row, 7)? * u.flow;
    let reverse = match optional(row, 14).unwrap_or("0") {
        "0" => CompressorReverse::Boost,
        "1" => CompressorReverse::Blocked,
        "2" => CompressorReverse::Bypass,
        _ => {
            return Err(field_error(
                "compressor",
                row[0],
                14,
                "invalid directionality",
            ));
        }
    };
    if reverse == CompressorReverse::Blocked && min < 0.0 {
        findings.push(Diagnostic::of(
            &MATGAS_BOUND,
            format!("{id}: tightened flow_min from {min} to 0 kg/s for forward-only compression"),
        ));
        min = 0.0;
    }
    let power = col("compressor", row, 5)?;
    // GasLib uses 1e100 as an unlimited shaft-power sentinel.
    if power < 1e100 {
        findings.push(Diagnostic::of(
            &MATGAS_DEVICE,
            format!("{id}: omitted shaft power limit {power:e}"),
        ));
    }
    if let Some(cost) = optional(row, 13) {
        findings.push(Diagnostic::of(
            &MATGAS_PRICE,
            format!("{id}: operating_cost {cost} retained in source only"),
        ));
    }
    let equipment = Equipment::Compressor {
        min_ratio: col("compressor", row, 3)?,
        max_ratio: col("compressor", row, 4)?,
        reverse,
        fuel_fraction: 0.0,
        cost_per_kg: 0.0,
        max_fuel_kg_s: None,
    };
    Ok((min, max, equipment))
}

fn regulator(
    row: &[&str],
    u: &Scales,
    id: &str,
    findings: &mut Vec<Diagnostic>,
) -> Result<(f64, Equipment), Error> {
    let mut lower = col("regulator", row, 5)? * u.flow;
    let reverse_bypass = match optional(row, 8) {
        None => lower < 0.0,
        Some("0" | "2") => true,
        Some("1") => false,
        Some(_) => {
            return Err(field_error(
                "regulator",
                row[0],
                8,
                "invalid directionality",
            ));
        }
    };
    if !reverse_bypass && lower < 0.0 {
        findings.push(Diagnostic::of(
            &MATGAS_DEVICE,
            format!(
                "{id}: directionality is forward only; tightened flow_min from {lower} to 0 kg/s"
            ),
        ));
        lower = 0.0;
    }
    Ok((
        lower,
        Equipment::Regulator {
            min_ratio: col("regulator", row, 3)?,
            max_ratio: col("regulator", row, 4)?,
            outlet_pressure: None,
            reverse_bypass,
        },
    ))
}

fn project_links(
    t: &Tables<'_>,
    u: &Scales,
    nodes: &mut [Node],
    junctions: &JunctionIds<'_>,
    findings: &mut Vec<Diagnostic>,
) -> Result<Vec<Link>, Error> {
    let mut links = Vec::new();
    for (kind, status) in [
        ("pipe", 8),
        ("short_pipe", 3),
        ("valve", 3),
        ("compressor", 12),
        ("regulator", 7),
    ] {
        for (index, row) in t.rows(kind).enumerate() {
            if !flag(kind, row, status, row[0])? {
                continue;
            }
            let id = format!("{kind}:{}", row[0]);
            let (Some(i), Some(j)) = (
                junction_index(junctions, kind, row, 1)?,
                junction_index(junctions, kind, row, 2)?,
            ) else {
                return Err(bad(format!("{id}: active link uses an inactive junction")));
            };
            let (mut min, mut max) = (None, None);
            let equipment = match kind {
                "pipe" => {
                    for k in [i, j] {
                        constrain_pressure(
                            &mut nodes[k],
                            col(kind, row, 6)? * u.pressure,
                            col(kind, row, 7)? * u.pressure,
                            &id,
                            findings,
                        )?;
                    }
                    (min, max) = pipe_bounds(t, index, u, &id)?;
                    if row.len() > 9 && !flag(kind, row, 9, row[0])? {
                        min = Some(min.unwrap_or(0.0).max(0.0));
                    }
                    pipe_equipment(row, u)?
                }
                "compressor" => {
                    for (k, lower, upper) in [(i, 8, 9), (j, 10, 11)] {
                        constrain_pressure(
                            &mut nodes[k],
                            col(kind, row, lower)? * u.pressure,
                            col(kind, row, upper)? * u.pressure,
                            &id,
                            findings,
                        )?;
                    }
                    let (lower, upper, equipment) = compressor(row, u, &id, findings)?;
                    min = Some(lower);
                    max = Some(upper);
                    equipment
                }
                "regulator" => {
                    let (lower, equipment) = regulator(row, u, &id, findings)?;
                    min = Some(lower);
                    max = Some(col(kind, row, 6)? * u.flow);
                    equipment
                }
                _ => {
                    if kind == "valve" {
                        findings.push(Diagnostic::of(&MATGAS_DEVICE,format!("{id}: modeled as an open equal-pressure connection; valve control omitted")));
                    }
                    if kind == "short_pipe" && row.len() > 4 && !flag(kind, row, 4, row[0])? {
                        min = Some(0.0);
                    }
                    Equipment::EqualPressure
                }
            };
            links.push(Link {
                id,
                from: nodes[i].id.clone(),
                to: nodes[j].id.clone(),
                min_flow: min,
                max_flow: max,
                equipment,
            });
        }
    }
    Ok(links)
}

fn project(t: &Tables<'_>, findings: &mut Vec<Diagnostic>) -> Result<GasCase, Error> {
    check_omissions(t, findings)?;
    let u = Scales::new(t)?;
    let (nodes, junctions) = project_nodes(t, &u, findings)?;
    let mut case = GasCase::new(nodes);
    project_terminals(t, &u, &mut case, &junctions)?;
    case.links = project_links(t, &u, &mut case.nodes, &junctions, findings)?;
    case.validate()?;
    Ok(case)
}

/// Read a fixed-topology SI or explicitly based per-unit MATGAS case.
pub fn read_matgas(input: impl IntoSource) -> Result<PioModule<GasCase>, Error> {
    let source = input.into_source()?.with_format(FormatId::new("matgas")?);
    let bytes = source.primary_buffer()?;
    let parse = || {
        let data = bytes.content_bytes();
        if data.len() > SOURCE_LIMIT {
            return Err(bad("MATGAS input exceeds 8 MiB"));
        }
        let text = std::str::from_utf8(data)
            .map_err(|e| bad("MATGAS input is not UTF-8").with_cause(e))?;
        let tables = Tables::parse(text)?;
        let mut findings = Vec::new();
        let case = project(&tables, &mut findings)?;
        PioModule::parsed(case, source.clone(), findings)
    };
    parse().map_err(|e| e.with_source(source))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SI: &str = "function mgc = tiny\nmgc.units='si'; mgc.sound_speed=350;\n\
        mgc.junction=[1 3e6 7e6 6e6 1 1 's;%';\n2 3e6 7e6 5e6 0 1];\n\
        mgc.pipe=[1 1 2 0.5 ... comment\n 30000 .01 3e6 7e6 1 1];\n\
        mgc.receipt=[1 1 0 20 5 1 1 2];mgc.delivery=[1 2 0 5 5 0 1];";

    #[test]
    fn reads_units_sign_and_retains_bytes() {
        let m = read_matgas(SI.as_bytes().to_vec()).unwrap();
        let q = m.value();
        assert!((q.nodes[0].fixed_pressure.unwrap() - 60.0).abs() < 1e-12);
        assert!((q.deliveries[0].nomination - 5.0).abs() < 1e-12);
        assert!(q.links[0].min_flow.is_none());
        let expected = 16.0 * 350.0_f64.powi(2) * 0.01 * 30000.0
            / (std::f64::consts::PI.powi(2) * 0.5_f64.powi(5) * 1e10);
        assert!(
            matches!(q.links[0].equipment, Equipment::Pipe {resistance} if (resistance - expected).abs() < 1e-12)
        );
        let buffer = m.source().unwrap().primary_buffer().unwrap();
        assert_eq!(buffer.content_bytes(), SI.as_bytes());
    }

    #[test]
    fn reads_explicit_per_unit_bases() {
        let p = SI
            .replace(
                "mgc.units='si';",
                "mgc.units='si'; mgc.is_per_unit=1;\n\
            mgc.base_pressure=1e7; mgc.base_length=10000; mgc.base_flow=10;",
            )
            .replace("3e6", ".3")
            .replace("7e6", ".7")
            .replace("6e6", ".6")
            .replace("5e6", ".5")
            .replace("30000", "3")
            .replace("0 20 5 1 1 2", "0 2 .5 1 1 20")
            .replace("0 5 5 0 1", "0 .5 .5 0 1");
        let imported = read_matgas(p.into_bytes()).unwrap();
        let reference = read_matgas(SI.as_bytes().to_vec()).unwrap();
        let actual = imported.value();
        let expected = reference.value();
        assert_eq!(actual.links, expected.links);
        assert_eq!(actual.receipts, expected.receipts);
        for (a, b) in actual.nodes.iter().zip(&expected.nodes) {
            assert!((a.initial_pressure.unwrap() - b.initial_pressure.unwrap()).abs() < 1e-12);
            assert!((a.min_pressure - b.min_pressure).abs() < 1e-12);
            assert!((a.max_pressure - b.max_pressure).abs() < 1e-12);
        }
    }

    #[test]
    fn rejects_executable_and_unclosed_input() {
        for text in [
            "mgc.units=system('anything');",
            "mgc.junction=[1 10 20 12 1 1",
        ] {
            assert!(read_matgas(text.as_bytes().to_vec()).is_err());
        }
    }
}

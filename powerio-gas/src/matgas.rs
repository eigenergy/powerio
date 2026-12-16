//! A text-only reader for the numeric GasModels MATGAS profile.

use super::{CompressorReverse, Equipment, FORMAT, GasCase, Link, Node, Receipt};
use powerio_core::{Diagnostic, Error, FormatId, IntoSource, PioModule};
use std::collections::BTreeMap;

const SOURCE_LIMIT: usize = 8 * 1024 * 1024;

powerio_core::diagnostic_codes! {
    INVALID_MATGAS = "READ.MATGAS.INVALID", Error, "invalid MATGAS data", category = Data;
    OMITTED = "TRANSFORM.MATGAS.OMITTED", Remark, "MATGAS information outside the hydraulic profile";
}

fn bad(message: impl Into<String>) -> Error {
    Error::new(&INVALID_MATGAS, message)
}

#[derive(Default)]
struct Tables<'a> {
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

impl<'a> Tables<'a> {
    fn parse(data: &'a str) -> Result<Self, Error> {
        let mut tables = Self::default();
        let tokens = tokens(data)?;
        let mut next = tokens.into_iter().peekable();
        while let Some(token) = next.next() {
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
                        } else if matches!(value, "[" | "=") {
                            return Err(bad(format!("unexpected expression in matrix {name}")));
                        } else {
                            row.push(value);
                        }
                    }
                    tables.rows.insert(name, rows);
                }
                Some(value) if !separator(value) && !matches!(value, "=" | "]") => {
                    if next.peek().is_some_and(|t| !separator(t)) {
                        return Err(bad(format!("MATGAS scalar {name} is not a literal")));
                    }
                    tables.fields.insert(name, value.trim_matches('\''));
                }
                _ => return Err(bad(format!("missing MATGAS value {name}"))),
            }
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

fn flag(row: &[&str], index: usize) -> Result<bool, Error> {
    match col(row, index)? {
        0.0 => Ok(false),
        1.0 => Ok(true),
        _ => Err(bad(format!("invalid binary flag in row {}", row[0]))),
    }
}

fn col(row: &[&str], index: usize) -> Result<f64, Error> {
    row.get(index)
        .and_then(|token| number(token))
        .ok_or_else(|| {
            bad(format!(
                "invalid column {} in row {}",
                index + 1,
                row.first().unwrap_or(&"?")
            ))
        })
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
            t.scalar("compressibility_factor")? * 8.314_462_618 * t.scalar("temperature")? / molar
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

fn constrain_pressure(node: &mut Node, lower: f64, upper: f64) -> Result<(), Error> {
    if upper == 0.0 && lower == 0.0 {
        return Ok(());
    }
    node.min_pressure = node.min_pressure.max(lower);
    node.max_pressure = node.max_pressure.min(upper);
    let bounds = node.min_pressure..=node.max_pressure;
    if bounds.is_empty() || node.fixed_pressure.is_some_and(|p| !bounds.contains(&p)) {
        return Err(bad(format!(
            "conflicting equipment pressure limits at {}",
            node.id
        )));
    }
    node.initial_pressure = node
        .initial_pressure
        .map(|p| p.clamp(node.min_pressure, node.max_pressure));
    Ok(())
}

type JunctionIds<'a> = BTreeMap<&'a str, Option<usize>>;

fn project_nodes<'a>(t: &'a Tables<'a>, u: &Scales) -> Result<(Vec<Node>, JunctionIds<'a>), Error> {
    let mut nodes = Vec::new();
    let mut junctions = BTreeMap::new();
    for row in t.rows("junction") {
        let id = row[0];
        let index = flag(row, 5)?.then_some(nodes.len());
        if junctions.insert(id, index).is_some() {
            return Err(bad(format!("duplicate junction {id}")));
        }
        if index.is_none() {
            continue;
        }
        let min = col(row, 1)? * u.pressure;
        let max = col(row, 2)? * u.pressure;
        if min <= 0.0 || min > max {
            return Err(bad(format!(
                "invalid positive pressure range at junction {id}"
            )));
        }
        let initial = col(row, 3)? * u.pressure;
        let fixed = matches!(col(row, 4)?, 1.0);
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
    nodes: &mut [Node],
    junctions: &JunctionIds<'_>,
) -> Result<Vec<Receipt>, Error> {
    let junction = |row: &[&str], index: usize| {
        row.get(index)
            .and_then(|id| junctions.get(id))
            .copied()
            .ok_or_else(|| bad(format!("unknown junction in row {}", row[0])))
    };
    let mut receipts = Vec::new();
    for kind in ["receipt", "delivery", "transfer"] {
        for row in t.rows(kind) {
            if !flag(row, 6)? {
                continue;
            }
            let i = junction(row, 1)?.ok_or_else(|| {
                bad(format!(
                    "active terminal {} uses an inactive junction",
                    row[0]
                ))
            })?;
            let q = col(row, 4)? * u.flow;
            if kind != "receipt" && q >= 0.0 {
                nodes[i].withdrawal += q;
                continue;
            }
            let nomination = if kind == "receipt" { q } else { -q };
            let (min_flow, max_flow) = if kind == "receipt" && flag(row, 5)? {
                (col(row, 2)? * u.flow, col(row, 3)? * u.flow)
            } else {
                (nomination, nomination)
            };
            receipts.push(Receipt {
                id: format!("{kind}:{}", row[0]),
                node: nodes[i].id.clone(),
                min_flow,
                max_flow,
                nomination,
                balancing: false,
                cost_per_kg: if kind == "receipt" && row.len() > 7 {
                    Some(col(row, 7)? / u.flow)
                } else {
                    None
                },
            });
        }
    }
    Ok(receipts)
}

fn junction_index(
    ids: &JunctionIds<'_>,
    row: &[&str],
    index: usize,
) -> Result<Option<usize>, Error> {
    row.get(index)
        .and_then(|id| ids.get(id))
        .copied()
        .ok_or_else(|| bad(format!("unknown junction in row {}", row[0])))
}

fn project_links(
    t: &Tables<'_>,
    u: &Scales,
    nodes: &mut [Node],
    junctions: &JunctionIds<'_>,
    cap: f64,
) -> Result<Vec<Link>, Error> {
    let mut links = Vec::new();
    for (kind, status) in [
        ("pipe", 8),
        ("short_pipe", 3),
        ("valve", 3),
        ("compressor", 12),
        ("regulator", 7),
    ] {
        for row in t.rows(kind) {
            if !flag(row, status)? {
                continue;
            }
            let (Some(i), Some(j)) = (
                junction_index(junctions, row, 1)?,
                junction_index(junctions, row, 2)?,
            ) else {
                return Err(bad(format!(
                    "active link {} uses an inactive junction",
                    row[0]
                )));
            };
            let (mut min, mut max) = (-cap, cap);
            let equipment = match kind {
                "pipe" => {
                    for k in [i, j] {
                        constrain_pressure(
                            &mut nodes[k],
                            col(row, 6)? * u.pressure,
                            col(row, 7)? * u.pressure,
                        )?;
                    }
                    let diameter = col(row, 3)? * u.diameter;
                    let length = col(row, 4)? * u.length;
                    let friction = col(row, 5)?;
                    if diameter <= 0.0 || length < 0.0 || friction < 0.0 {
                        return Err(bad(format!("invalid pipe geometry in row {}", row[0])));
                    }
                    if row.get(9) == Some(&"0") {
                        min = 0.0;
                    }
                    let resistance = 16.0 * u.wave_speed_squared * friction * length
                        / (std::f64::consts::PI.powi(2) * diameter.powi(5) * 1e10);
                    if length == 0.0 || friction == 0.0 {
                        Equipment::EqualPressure
                    } else {
                        Equipment::Pipe { resistance }
                    }
                }
                "compressor" => {
                    for (k, lower, upper) in [(i, 8, 9), (j, 10, 11)] {
                        constrain_pressure(
                            &mut nodes[k],
                            col(row, lower)? * u.pressure,
                            col(row, upper)? * u.pressure,
                        )?;
                    }
                    min = col(row, 6)? * u.flow;
                    max = col(row, 7)? * u.flow;
                    let reverse = match row.get(14).copied().unwrap_or("0") {
                        "0" => CompressorReverse::Boost,
                        "1" => CompressorReverse::Blocked,
                        "2" => CompressorReverse::Bypass,
                        _ => return Err(bad(format!("unknown compressor type in row {}", row[0]))),
                    };
                    if reverse == CompressorReverse::Blocked {
                        min = min.max(0.0);
                    }
                    Equipment::Compressor {
                        min_ratio: col(row, 3)?,
                        max_ratio: col(row, 4)?,
                        reverse,
                        fuel_fraction: 0.0,
                        cost_per_kg: 0.0,
                        max_fuel_kg_s: None,
                    }
                }
                "regulator" => {
                    min = col(row, 5)? * u.flow;
                    max = col(row, 6)? * u.flow;
                    Equipment::Regulator {
                        min_ratio: col(row, 3)?,
                        max_ratio: col(row, 4)?,
                        outlet_pressure: None,
                        reverse_bypass: min < 0.0,
                    }
                }
                _ => Equipment::EqualPressure,
            };
            links.push(Link {
                id: format!("{kind}:{}", row[0]),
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
    let u = Scales::new(t)?;
    let (mut nodes, junctions) = project_nodes(t, &u)?;
    let receipts = project_terminals(t, &u, &mut nodes, &junctions)?;
    let cap = receipts
        .iter()
        .map(|r| r.max_flow)
        .sum::<f64>()
        .max(nodes.iter().map(|n| n.withdrawal).sum::<f64>())
        .max(1.0);
    let links = project_links(t, &u, &mut nodes, &junctions, cap)?;
    let supported = [
        "junction",
        "receipt",
        "delivery",
        "transfer",
        "pipe",
        "short_pipe",
        "valve",
        "compressor",
        "regulator",
    ];
    for table in t.rows.keys().filter(|table| !supported.contains(table)) {
        if t.rows(table).next().is_some() {
            findings.push(Diagnostic::of(&OMITTED, format!("omitted mgc.{table}")));
        }
    }
    if t.rows("compressor").next().is_some() {
        findings.push(Diagnostic::of(
            &OMITTED,
            "compressor shaft power is outside the simplified ratio model",
        ));
    }
    findings.push(Diagnostic::of(&OMITTED,
        "fixed deliveries use nominations, and unspecified pipe flow caps use aggregate network throughput"));
    let case = GasCase {
        format: FORMAT.into(),
        nodes,
        links,
        receipts,
        schedule: None,
    };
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
        assert!((q.nodes[1].withdrawal - 5.0).abs() < 1e-12);
        assert!(q.links[0].min_flow < 0.0);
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

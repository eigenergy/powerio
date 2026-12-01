//! The EPANET `.inp` reader and canonical writer.
//!
//! The reader follows the EPANET 2.2 input file format. Sections the model
//! types become table rows; every other section is kept line for line in
//! [`WaterNetwork::retained`] and written back unchanged. The canonical writer
//! prints each number as its shortest round trip representation, so reading
//! a canonical write recovers the exact network.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use powerio_core::{Diagnostic, Error};

use crate::diagnostics::codes;
use crate::model::{
    Curve, Demand, FlowUnits, HeadlossFormula, Junction, LinkStatus, Pattern, Pipe, Pump,
    PumpCharacteristic, Reservoir, RetainedSection, StatusOverride, Tank, Valve, ValveKind,
    ValveSetting, WaterNetwork,
};

/// The reader's result: the network and its non-fatal findings.
#[non_exhaustive]
pub struct InpRead {
    pub network: WaterNetwork,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Title,
    Junctions,
    Reservoirs,
    Tanks,
    Pipes,
    Pumps,
    Valves,
    Demands,
    Status,
    Patterns,
    Curves,
    Emitters,
    Options,
    Times,
    Coordinates,
    Vertices,
    Retained,
    End,
}

fn section_of(name: &str) -> Section {
    match name {
        "TITLE" => Section::Title,
        "JUNCTIONS" => Section::Junctions,
        "RESERVOIRS" => Section::Reservoirs,
        "TANKS" => Section::Tanks,
        "PIPES" => Section::Pipes,
        "PUMPS" => Section::Pumps,
        "VALVES" => Section::Valves,
        "DEMANDS" => Section::Demands,
        "STATUS" => Section::Status,
        "PATTERNS" => Section::Patterns,
        "CURVES" => Section::Curves,
        "EMITTERS" => Section::Emitters,
        "OPTIONS" => Section::Options,
        "TIMES" => Section::Times,
        "COORDINATES" => Section::Coordinates,
        "VERTICES" => Section::Vertices,
        "END" => Section::End,
        _ => Section::Retained,
    }
}

/// Sections retained verbatim that EPANET defines; anything else is
/// reported as unknown as well as retained.
const KNOWN_RETAINED: &[&str] = &[
    "CONTROLS",
    "RULES",
    "ENERGY",
    "QUALITY",
    "SOURCES",
    "REACTIONS",
    "MIXING",
    "REPORT",
    "LABELS",
    "BACKDROP",
    "TAGS",
    "LEAKAGE",
];

/// Split a data line into tokens. Double quoted tokens may hold spaces
/// (EPANET 2.2 IDs).
fn tokenize(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '"' {
            chars.next();
            let mut token = String::new();
            for c in chars.by_ref() {
                if c == '"' {
                    break;
                }
                token.push(c);
            }
            tokens.push(token);
        } else {
            let mut token = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() {
                    break;
                }
                token.push(c);
                chars.next();
            }
            tokens.push(token);
        }
    }
    tokens
}

struct Reader {
    net: WaterNetwork,
    diagnostics: Vec<Diagnostic>,
    /// Junctions with `[DEMANDS]` rows, whose `[JUNCTIONS]` demand is replaced.
    demand_rows: Vec<(String, Demand)>,
    emitters: Vec<(String, f64)>,
    pending_curve_kind: Option<String>,
    line_no: usize,
    /// Where each pattern and curve ID sits in its table: their rows add to
    /// the first definition, found here rather than by a scan per row.
    pattern_at: HashMap<String, usize>,
    curve_at: HashMap<String, usize>,
}

fn malformed(line_no: usize, message: impl std::fmt::Display) -> Error {
    Error::new(
        &codes::PARSE_INP_MALFORMED,
        format!("line {line_no}: {message}"),
    )
}

impl Reader {
    fn num(&self, tokens: &[String], i: usize, what: &str) -> Result<f64, Error> {
        let token = tokens
            .get(i)
            .ok_or_else(|| malformed(self.line_no, format!("missing {what}")))?;
        parse_number(token)
            .ok_or_else(|| malformed(self.line_no, format!("{what} `{token}` is not a number")))
    }

    fn opt_num(&self, tokens: &[String], i: usize, what: &str) -> Result<Option<f64>, Error> {
        if tokens.get(i).is_some() {
            self.num(tokens, i, what).map(Some)
        } else {
            Ok(None)
        }
    }

    fn need(&self, tokens: &[String], n: usize, section: &str) -> Result<(), Error> {
        if tokens.len() < n {
            return Err(malformed(
                self.line_no,
                format!(
                    "a {section} row needs at least {n} fields, found {}",
                    tokens.len()
                ),
            ));
        }
        Ok(())
    }

    fn extra(&mut self, tokens: &[String], max: usize, section: &str) {
        if tokens.len() > max {
            self.diagnostics.push(Diagnostic::of(
                &codes::READ_INP_EXTRA_FIELDS,
                format!(
                    "line {}: a {section} row has {} fields; fields after {max} were ignored",
                    self.line_no,
                    tokens.len()
                ),
            ));
        }
    }

    #[allow(clippy::too_many_lines)] // one arm per section
    fn row(
        &mut self,
        section: Section,
        tokens: &[String],
        comment: Option<&str>,
    ) -> Result<(), Error> {
        match section {
            Section::Junctions => {
                self.need(tokens, 2, "[JUNCTIONS]")?;
                self.extra(tokens, 4, "[JUNCTIONS]");
                let demand = self.opt_num(tokens, 2, "demand")?;
                self.net.junctions.push(Junction {
                    id: tokens[0].clone(),
                    elevation: self.num(tokens, 1, "elevation")?,
                    demands: demand
                        .map(|base| Demand {
                            base,
                            pattern: tokens.get(3).cloned(),
                            category: None,
                        })
                        .into_iter()
                        .collect(),
                    emitter_coefficient: None,
                });
            }
            Section::Reservoirs => {
                self.need(tokens, 2, "[RESERVOIRS]")?;
                self.extra(tokens, 3, "[RESERVOIRS]");
                self.net.reservoirs.push(Reservoir {
                    id: tokens[0].clone(),
                    head: self.num(tokens, 1, "head")?,
                    head_pattern: tokens.get(2).cloned(),
                });
            }
            Section::Tanks => {
                // EPANET reads the minimum volume as zero when it is absent.
                self.need(tokens, 6, "[TANKS]")?;
                self.extra(tokens, 9, "[TANKS]");
                let volume_curve = tokens.get(7).filter(|t| t.as_str() != "*").cloned();
                let overflow = match tokens.get(8).map(|t| t.to_ascii_uppercase()) {
                    None => None,
                    Some(t) if t == "YES" => Some(true),
                    Some(t) if t == "NO" => Some(false),
                    Some(t) => {
                        return Err(malformed(
                            self.line_no,
                            format!("tank overflow `{t}` is not YES or NO"),
                        ));
                    }
                };
                self.net.tanks.push(Tank {
                    id: tokens[0].clone(),
                    elevation: self.num(tokens, 1, "elevation")?,
                    initial_level: self.num(tokens, 2, "initial level")?,
                    min_level: self.num(tokens, 3, "minimum level")?,
                    max_level: self.num(tokens, 4, "maximum level")?,
                    diameter: self.num(tokens, 5, "diameter")?,
                    min_volume: if tokens.len() > 6 {
                        self.num(tokens, 6, "minimum volume")?
                    } else {
                        0.0
                    },
                    volume_curve,
                    overflow,
                });
            }
            Section::Pipes => {
                self.need(tokens, 6, "[PIPES]")?;
                self.extra(tokens, 8, "[PIPES]");
                let (minor_loss, status) = match (tokens.get(6), tokens.get(7)) {
                    (None, _) => (0.0, LinkStatus::Open),
                    (Some(t), None) => match LinkStatus::from_keyword(t) {
                        Some(s) => (0.0, s),
                        None => (self.num(tokens, 6, "minor loss")?, LinkStatus::Open),
                    },
                    (Some(_), Some(s)) => (
                        self.num(tokens, 6, "minor loss")?,
                        LinkStatus::from_keyword(s).ok_or_else(|| {
                            malformed(
                                self.line_no,
                                format!("pipe status `{s}` is not Open, Closed, or CV"),
                            )
                        })?,
                    ),
                };
                self.net.pipes.push(Pipe {
                    id: tokens[0].clone(),
                    node1: tokens[1].clone(),
                    node2: tokens[2].clone(),
                    length: self.num(tokens, 3, "length")?,
                    diameter: self.num(tokens, 4, "diameter")?,
                    roughness: self.num(tokens, 5, "roughness")?,
                    minor_loss,
                    status,
                });
            }
            Section::Pumps => {
                self.need(tokens, 4, "[PUMPS]")?;
                let mut characteristic = None;
                let mut speed = None;
                let mut speed_pattern = None;
                let mut i = 3;
                while i < tokens.len() {
                    let key = tokens[i].to_ascii_uppercase();
                    let value = tokens.get(i + 1).ok_or_else(|| {
                        malformed(self.line_no, format!("pump keyword `{key}` has no value"))
                    })?;
                    match key.as_str() {
                        "HEAD" => {
                            characteristic = Some(PumpCharacteristic::HeadCurve(value.clone()));
                        }
                        "POWER" => {
                            characteristic = Some(PumpCharacteristic::Power(self.num(
                                tokens,
                                i + 1,
                                "pump power",
                            )?));
                        }
                        "SPEED" => speed = Some(self.num(tokens, i + 1, "pump speed")?),
                        "PATTERN" => speed_pattern = Some(value.clone()),
                        _ => {
                            return Err(malformed(
                                self.line_no,
                                format!(
                                    "pump keyword `{key}` is not HEAD, POWER, SPEED, or PATTERN (the pre-2.0 numeric pump format is not read)"
                                ),
                            ));
                        }
                    }
                    i += 2;
                }
                let characteristic = characteristic.ok_or_else(|| {
                    malformed(self.line_no, "a pump needs a HEAD curve or a POWER value")
                })?;
                self.net.pumps.push(Pump {
                    id: tokens[0].clone(),
                    node1: tokens[1].clone(),
                    node2: tokens[2].clone(),
                    characteristic,
                    speed,
                    speed_pattern,
                });
            }
            Section::Valves => {
                self.need(tokens, 6, "[VALVES]")?;
                self.extra(tokens, 7, "[VALVES]");
                let kind = ValveKind::from_keyword(&tokens[4]).ok_or_else(|| {
                    malformed(
                        self.line_no,
                        format!("valve type `{}` is not one EPANET defines", tokens[4]),
                    )
                })?;
                let setting = if kind == ValveKind::Gpv {
                    ValveSetting::Curve(tokens[5].clone())
                } else {
                    ValveSetting::Value(self.num(tokens, 5, "valve setting")?)
                };
                self.net.valves.push(Valve {
                    id: tokens[0].clone(),
                    node1: tokens[1].clone(),
                    node2: tokens[2].clone(),
                    diameter: self.num(tokens, 3, "diameter")?,
                    kind,
                    setting,
                    minor_loss: self.opt_num(tokens, 6, "minor loss")?.unwrap_or(0.0),
                });
            }
            Section::Demands => {
                self.need(tokens, 2, "[DEMANDS]")?;
                self.extra(tokens, 3, "[DEMANDS]");
                let demand = Demand {
                    base: self.num(tokens, 1, "demand")?,
                    pattern: tokens.get(2).cloned(),
                    category: comment
                        .map(str::trim)
                        .filter(|c| !c.is_empty())
                        .map(str::to_owned),
                };
                self.demand_rows.push((tokens[0].clone(), demand));
            }
            Section::Status => {
                self.need(tokens, 2, "[STATUS]")?;
                self.extra(tokens, 2, "[STATUS]");
                let value = match LinkStatus::from_keyword(&tokens[1]) {
                    Some(s) => StatusOverride::Status(s),
                    None => StatusOverride::Setting(self.num(tokens, 1, "status or setting")?),
                };
                self.net.status.push((tokens[0].clone(), value));
            }
            Section::Patterns => {
                self.need(tokens, 1, "[PATTERNS]")?;
                let mut values = Vec::with_capacity(tokens.len() - 1);
                for i in 1..tokens.len() {
                    values.push(self.num(tokens, i, "pattern multiplier")?);
                }
                if let Some(&i) = self.pattern_at.get(&tokens[0]) {
                    self.net.patterns[i].multipliers.extend(values);
                } else {
                    self.pattern_at
                        .insert(tokens[0].clone(), self.net.patterns.len());
                    self.net.patterns.push(Pattern {
                        id: tokens[0].clone(),
                        multipliers: values,
                    });
                }
            }
            Section::Curves => {
                self.need(tokens, 3, "[CURVES]")?;
                self.extra(tokens, 3, "[CURVES]");
                let point = (
                    self.num(tokens, 1, "curve x")?,
                    self.num(tokens, 2, "curve y")?,
                );
                if let Some(&i) = self.curve_at.get(&tokens[0]) {
                    self.net.curves[i].points.push(point);
                } else {
                    self.curve_at
                        .insert(tokens[0].clone(), self.net.curves.len());
                    self.net.curves.push(Curve {
                        id: tokens[0].clone(),
                        kind: self.pending_curve_kind.take(),
                        points: vec![point],
                    });
                }
            }
            Section::Emitters => {
                self.need(tokens, 2, "[EMITTERS]")?;
                self.extra(tokens, 2, "[EMITTERS]");
                let k = self.num(tokens, 1, "emitter coefficient")?;
                self.emitters.push((tokens[0].clone(), k));
            }
            Section::Options | Section::Times => {
                let key = tokens[0].clone();
                let value = tokens[1..].join(" ");
                if section == Section::Options {
                    self.option(&key, &tokens[1..])?;
                    self.net.options_raw.push((key, value));
                } else {
                    self.time(&key, &tokens[1..])?;
                    self.net.times_raw.push((key, value));
                }
            }
            Section::Coordinates | Section::Vertices => {
                self.need(tokens, 3, "[COORDINATES]/[VERTICES]")?;
                self.extra(tokens, 3, "[COORDINATES]/[VERTICES]");
                let row = (
                    tokens[0].clone(),
                    self.num(tokens, 1, "x")?,
                    self.num(tokens, 2, "y")?,
                );
                if section == Section::Coordinates {
                    self.net.coordinates.push(row);
                } else {
                    self.net.vertices.push(row);
                }
            }
            Section::Title | Section::Retained | Section::End => {
                unreachable!("handled by the caller")
            }
        }
        Ok(())
    }

    fn option(&mut self, key: &str, rest: &[String]) -> Result<(), Error> {
        let upper = key.to_ascii_uppercase();
        let second = rest.first().map(|s| s.to_ascii_uppercase());
        let value_at = |i: usize| rest.get(i).map(String::as_str);
        let o = &mut self.net.options;
        match (upper.as_str(), second.as_deref()) {
            ("UNITS", _) => {
                let word = value_at(0).unwrap_or_default();
                o.flow_units = FlowUnits::from_keyword(word).ok_or_else(|| {
                    malformed(
                        self.line_no,
                        format!("flow units `{word}` are not an EPANET unit"),
                    )
                })?;
            }
            ("HEADLOSS", _) => {
                let word = value_at(0).unwrap_or_default();
                o.headloss = HeadlossFormula::from_keyword(word).ok_or_else(|| {
                    malformed(
                        self.line_no,
                        format!("headloss `{word}` is not H-W, D-W, or C-M"),
                    )
                })?;
            }
            ("SPECIFIC", Some("GRAVITY")) => {
                o.specific_gravity = option_number(self.line_no, value_at(1))?;
            }
            ("VISCOSITY", _) => o.viscosity = option_number(self.line_no, value_at(0))?,
            ("PATTERN", _) => o.default_pattern = value_at(0).map(str::to_owned),
            ("DEMAND", Some("MULTIPLIER")) => {
                o.demand_multiplier = option_number(self.line_no, value_at(1))?;
            }
            ("EMITTER", Some("EXPONENT")) => {
                o.emitter_exponent = option_number(self.line_no, value_at(1))?;
            }
            _ => {}
        }
        Ok(())
    }

    fn time(&mut self, key: &str, rest: &[String]) -> Result<(), Error> {
        let upper = key.to_ascii_uppercase();
        let second = rest.first().map(|s| s.to_ascii_uppercase());
        let t = &mut self.net.times;
        let parse_at = |i: usize| parse_duration(&rest[i.min(rest.len())..]);
        let target = match (upper.as_str(), second.as_deref()) {
            ("DURATION", _) => Some((&mut t.duration, 0)),
            ("HYDRAULIC", Some("TIMESTEP")) => Some((&mut t.hydraulic_timestep, 1)),
            ("PATTERN", Some("TIMESTEP")) => Some((&mut t.pattern_timestep, 1)),
            ("PATTERN", Some("START")) => Some((&mut t.pattern_start, 1)),
            _ => None,
        };
        if let Some((slot, offset)) = target {
            *slot = parse_at(offset).ok_or_else(|| {
                malformed(
                    self.line_no,
                    format!("time `{}` does not parse", rest.join(" ")),
                )
            })?;
        }
        Ok(())
    }

    fn finish(mut self) -> Result<InpRead, Error> {
        // [DEMANDS] replaces the [JUNCTIONS] demand of each junction it names.
        let mut replaced: HashSet<String> = HashSet::new();
        // The first junction with each ID, as a scan would find it.
        let mut junction_at: HashMap<String, usize> = HashMap::new();
        for (i, j) in self.net.junctions.iter().enumerate() {
            junction_at.entry(j.id.clone()).or_insert(i);
        }
        for (id, demand) in std::mem::take(&mut self.demand_rows) {
            let Some(j) = junction_at.get(&id).map(|&i| &mut self.net.junctions[i]) else {
                self.diagnostics.push(Diagnostic::of(
                    &codes::VALIDATE_WATER_UNKNOWN_REFERENCE,
                    format!("[DEMANDS] names `{id}`, which is not a junction; the row was ignored"),
                ));
                continue;
            };
            if replaced.insert(id) {
                j.demands.clear();
            }
            j.demands.push(demand);
        }
        for (id, k) in std::mem::take(&mut self.emitters) {
            match junction_at.get(&id).map(|&i| &mut self.net.junctions[i]) {
                Some(j) => j.emitter_coefficient = Some(k),
                None => self.diagnostics.push(Diagnostic::of(
                    &codes::VALIDATE_WATER_UNKNOWN_REFERENCE,
                    format!(
                        "[EMITTERS] names `{id}`, which is not a junction; the row was ignored"
                    ),
                )),
            }
        }
        validate(&self.net, &mut self.diagnostics)?;
        Ok(InpRead {
            network: self.net,
            diagnostics: self.diagnostics,
        })
    }
}

fn option_number(line_no: usize, token: Option<&str>) -> Result<f64, Error> {
    let token = token.ok_or_else(|| malformed(line_no, "an option has no value"))?;
    parse_number(token)
        .ok_or_else(|| malformed(line_no, format!("option value `{token}` is not a number")))
}

/// Parse a number as EPANET does: decimal, with an optional exponent.
fn parse_number(token: &str) -> Option<f64> {
    token.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Parse an EPANET time: `h:mm[:ss]`, or a decimal with an optional unit
/// (`SEC`, `MIN`, `HOURS`, `DAYS`; hours by default). AM and PM clock times
/// are not durations and are refused.
pub(crate) fn parse_duration(tokens: &[String]) -> Option<u64> {
    let value = tokens.first()?;
    let unit = tokens.get(1).map(|u| u.to_ascii_uppercase());
    if value.contains(':') {
        let mut seconds = 0.0;
        let mut scale = 3_600.0;
        for part in value.split(':') {
            seconds += part.parse::<f64>().ok()? * scale;
            scale /= 60.0;
        }
        return Some(seconds.round() as u64);
    }
    let v = value.parse::<f64>().ok()?;
    let factor = match unit.as_deref() {
        None => 3_600.0,
        Some(u) if u.starts_with("SEC") => 1.0,
        Some(u) if u.starts_with("MIN") => 60.0,
        Some(u) if u.starts_with("HOUR") => 3_600.0,
        Some(u) if u.starts_with("DAY") => 86_400.0,
        Some(_) => return None,
    };
    (v >= 0.0).then(|| (v * factor).round() as u64)
}

/// Check identities and references.
fn validate(net: &WaterNetwork, diagnostics: &mut Vec<Diagnostic>) -> Result<(), Error> {
    let mut nodes = HashSet::new();
    for id in net
        .junctions
        .iter()
        .map(|j| &j.id)
        .chain(net.reservoirs.iter().map(|r| &r.id))
        .chain(net.tanks.iter().map(|t| &t.id))
    {
        if !nodes.insert(id.as_str()) {
            return Err(Error::new(
                &codes::VALIDATE_WATER_DUPLICATE_ID,
                format!("node ID `{id}` is defined twice"),
            ));
        }
    }
    let mut links = HashSet::new();
    let ends = net
        .pipes
        .iter()
        .map(|p| (&p.id, &p.node1, &p.node2))
        .chain(net.pumps.iter().map(|p| (&p.id, &p.node1, &p.node2)))
        .chain(net.valves.iter().map(|v| (&v.id, &v.node1, &v.node2)));
    for (id, n1, n2) in ends {
        if !links.insert(id.as_str()) {
            return Err(Error::new(
                &codes::VALIDATE_WATER_DUPLICATE_ID,
                format!("link ID `{id}` is defined twice"),
            ));
        }
        for n in [n1, n2] {
            if !nodes.contains(n.as_str()) {
                return Err(Error::new(
                    &codes::VALIDATE_WATER_UNKNOWN_NODE,
                    format!("link `{id}` names node `{n}`, which is not defined"),
                ));
            }
        }
    }
    let mut unknown = |kind: &str, id: &str, owner: &str| {
        diagnostics.push(Diagnostic::of(
            &codes::VALIDATE_WATER_UNKNOWN_REFERENCE,
            format!("{owner} names {kind} `{id}`, which is not defined"),
        ));
    };
    let patterns: HashSet<&str> = net.patterns.iter().map(|p| p.id.as_str()).collect();
    let curves: HashSet<&str> = net.curves.iter().map(|c| c.id.as_str()).collect();
    let has_pattern = |id: &str| patterns.contains(id);
    let has_curve = |id: &str| curves.contains(id);
    for j in &net.junctions {
        for d in &j.demands {
            if let Some(p) = d.pattern.as_deref().filter(|p| !has_pattern(p)) {
                unknown("pattern", p, &format!("junction `{}`", j.id));
            }
        }
    }
    for r in &net.reservoirs {
        if let Some(p) = r.head_pattern.as_deref().filter(|p| !has_pattern(p)) {
            unknown("pattern", p, &format!("reservoir `{}`", r.id));
        }
    }
    for t in &net.tanks {
        if let Some(c) = t.volume_curve.as_deref().filter(|c| !has_curve(c)) {
            unknown("curve", c, &format!("tank `{}`", t.id));
        }
    }
    for p in &net.pumps {
        if let PumpCharacteristic::HeadCurve(c) = &p.characteristic
            && !has_curve(c)
        {
            unknown("curve", c, &format!("pump `{}`", p.id));
        }
        if let Some(pat) = p.speed_pattern.as_deref().filter(|q| !has_pattern(q)) {
            unknown("pattern", pat, &format!("pump `{}`", p.id));
        }
    }
    for v in &net.valves {
        if let ValveSetting::Curve(c) = &v.setting
            && !has_curve(c)
        {
            unknown("curve", c, &format!("valve `{}`", v.id));
        }
    }
    if let Some(p) = net
        .options
        .default_pattern
        .as_deref()
        .filter(|p| !has_pattern(p))
    {
        unknown("pattern", p, "the PATTERN option");
    }
    for (id, _) in &net.status {
        if !links.contains(id.as_str()) {
            unknown("link", id, "[STATUS]");
        }
    }
    Ok(())
}

/// Read EPANET `.inp` text.
#[allow(clippy::too_many_lines)]
pub fn read_inp(text: &str) -> Result<InpRead, Error> {
    let mut reader = Reader {
        net: WaterNetwork::default(),
        diagnostics: Vec::new(),
        demand_rows: Vec::new(),
        emitters: Vec::new(),
        pending_curve_kind: None,
        line_no: 0,
        pattern_at: HashMap::new(),
        curve_at: HashMap::new(),
    };
    let mut section: Option<Section> = None;
    let mut retained_index: Option<usize> = None;
    for (index, raw) in text.lines().enumerate() {
        reader.line_no = index + 1;
        let (data, comment) = match raw.find(';') {
            Some(at) => (&raw[..at], Some(&raw[at + 1..])),
            None => (raw, None),
        };
        let trimmed = data.trim();
        if trimmed.starts_with('[') {
            let name = trimmed
                .trim_start_matches('[')
                .split(']')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_uppercase();
            let kind = section_of(&name);
            retained_index = None;
            if kind == Section::Retained {
                if !KNOWN_RETAINED.contains(&name.as_str()) {
                    reader.diagnostics.push(Diagnostic::of(
                        &codes::READ_INP_SECTION_RETAINED,
                        format!("line {}: section [{name}] is not an EPANET section; it is kept verbatim", reader.line_no),
                    ));
                }
                let existing = reader.net.retained.iter().position(|s| s.name == name);
                retained_index = Some(existing.unwrap_or_else(|| {
                    reader.net.retained.push(RetainedSection {
                        name: name.clone(),
                        lines: Vec::new(),
                    });
                    reader.net.retained.len() - 1
                }));
            }
            if kind == Section::End {
                break;
            }
            section = Some(kind);
            continue;
        }
        if section == Some(Section::Curves)
            && trimmed.is_empty()
            && let Some(comment) = comment
        {
            let head = comment
                .trim()
                .split(':')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_uppercase();
            if matches!(
                head.as_str(),
                "PUMP" | "EFFICIENCY" | "VOLUME" | "HEADLOSS" | "GENERIC"
            ) {
                reader.pending_curve_kind = Some(head);
            }
            continue;
        }
        let Some(current) = section else {
            if !trimmed.is_empty() {
                reader.diagnostics.push(Diagnostic::of(
                    &codes::READ_INP_LINE_OUTSIDE_SECTION,
                    format!("line {} precedes the first section header", reader.line_no),
                ));
            }
            continue;
        };
        match current {
            Section::Title => {
                // The title keeps its text, including any `;`.
                if !raw.trim().is_empty() {
                    reader.net.title.push(raw.trim().to_owned());
                }
            }
            Section::Retained => {
                if !trimmed.is_empty()
                    && let Some(i) = retained_index
                {
                    reader.net.retained[i].lines.push(trimmed.to_owned());
                }
            }
            Section::End => unreachable!("the loop stops at [END]"),
            _ => {
                if trimmed.is_empty() {
                    continue;
                }
                let tokens = tokenize(trimmed);
                reader.row(current, &tokens, comment)?;
            }
        }
    }
    reader.finish()
}

/// Quote an ID that holds whitespace or would read as a comment.
/// A typed `[OPTIONS]` field, named by a stated line's leading keywords.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OptionField {
    Units,
    Headloss,
    SpecificGravity,
    Viscosity,
    Pattern,
    DemandMultiplier,
    EmitterExponent,
}

impl OptionField {
    const ALL: [Self; 7] = [
        Self::Units,
        Self::Headloss,
        Self::SpecificGravity,
        Self::Viscosity,
        Self::Pattern,
        Self::DemandMultiplier,
        Self::EmitterExponent,
    ];

    /// The field a stated `key value` line sets, as the reader reads it.
    fn of(key: &str, value: &str) -> Option<Self> {
        let second = value
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_uppercase();
        Some(match (key.to_ascii_uppercase().as_str(), second.as_str()) {
            ("UNITS", _) => Self::Units,
            ("HEADLOSS", _) => Self::Headloss,
            ("SPECIFIC", "GRAVITY") => Self::SpecificGravity,
            ("VISCOSITY", _) => Self::Viscosity,
            ("PATTERN", _) => Self::Pattern,
            ("DEMAND", "MULTIPLIER") => Self::DemandMultiplier,
            ("EMITTER", "EXPONENT") => Self::EmitterExponent,
            _ => return None,
        })
    }

    /// Whether a stated value still reads as `o`'s value.
    #[allow(clippy::float_cmp)] // the stated text parses to the stored value exactly or not
    fn holds(self, o: &crate::model::HydraulicOptions, value: &str) -> bool {
        let words: Vec<&str> = value.split_whitespace().collect();
        let num = |i: usize| words.get(i).and_then(|t| parse_number(t));
        let first = words.first().copied().unwrap_or("");
        match self {
            Self::Units => FlowUnits::from_keyword(first) == Some(o.flow_units),
            Self::Headloss => HeadlossFormula::from_keyword(first) == Some(o.headloss),
            Self::SpecificGravity => num(1) == Some(o.specific_gravity),
            Self::Viscosity => num(0) == Some(o.viscosity),
            Self::Pattern => o.default_pattern.as_deref() == Some(value),
            Self::DemandMultiplier => num(1) == Some(o.demand_multiplier),
            Self::EmitterExponent => num(1) == Some(o.emitter_exponent),
        }
    }

    #[allow(clippy::float_cmp)] // a default is stated exactly or not at all
    fn differs_from_default(self, o: &crate::model::HydraulicOptions) -> bool {
        let d = crate::model::HydraulicOptions::default();
        match self {
            Self::Units => o.flow_units != d.flow_units,
            Self::Headloss => o.headloss != d.headloss,
            Self::SpecificGravity => o.specific_gravity != d.specific_gravity,
            Self::Viscosity => o.viscosity != d.viscosity,
            Self::Pattern => o.default_pattern.is_some(),
            Self::DemandMultiplier => o.demand_multiplier != d.demand_multiplier,
            Self::EmitterExponent => o.emitter_exponent != d.emitter_exponent,
        }
    }

    /// The line stating `o`'s value; `None` for a default pattern removed.
    fn line(self, o: &crate::model::HydraulicOptions) -> Option<String> {
        Some(match self {
            Self::Units => format!("Units\t{}", o.flow_units.keyword()),
            Self::Headloss => format!("Headloss\t{}", o.headloss.keyword()),
            Self::SpecificGravity => format!("Specific Gravity\t{}", o.specific_gravity),
            Self::Viscosity => format!("Viscosity\t{}", o.viscosity),
            Self::Pattern => format!("Pattern\t{}", id(o.default_pattern.as_deref()?)),
            Self::DemandMultiplier => format!("Demand Multiplier\t{}", o.demand_multiplier),
            Self::EmitterExponent => format!("Emitter Exponent\t{}", o.emitter_exponent),
        })
    }
}

/// A typed `[TIMES]` field, named by a stated line's leading keywords.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TimeField {
    Duration,
    HydraulicTimestep,
    PatternTimestep,
    PatternStart,
}

impl TimeField {
    const ALL: [Self; 4] = [
        Self::Duration,
        Self::HydraulicTimestep,
        Self::PatternTimestep,
        Self::PatternStart,
    ];

    fn of(key: &str, value: &str) -> Option<Self> {
        let second = value
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_uppercase();
        Some(match (key.to_ascii_uppercase().as_str(), second.as_str()) {
            ("DURATION", _) => Self::Duration,
            ("HYDRAULIC", "TIMESTEP") => Self::HydraulicTimestep,
            ("PATTERN", "TIMESTEP") => Self::PatternTimestep,
            ("PATTERN", "START") => Self::PatternStart,
            _ => return None,
        })
    }

    fn get(self, t: &crate::model::TimeOptions) -> u64 {
        match self {
            Self::Duration => t.duration,
            Self::HydraulicTimestep => t.hydraulic_timestep,
            Self::PatternTimestep => t.pattern_timestep,
            Self::PatternStart => t.pattern_start,
        }
    }

    /// Whether a stated value still reads as `t`'s value.
    fn holds(self, t: &crate::model::TimeOptions, value: &str) -> bool {
        let words: Vec<String> = value.split_whitespace().map(str::to_owned).collect();
        let offset = usize::from(self != Self::Duration);
        parse_duration(words.get(offset..).unwrap_or_default()) == Some(self.get(t))
    }

    fn line(self, t: &crate::model::TimeOptions) -> String {
        let keyword = match self {
            Self::Duration => "Duration",
            Self::HydraulicTimestep => "Hydraulic Timestep",
            Self::PatternTimestep => "Pattern Timestep",
            Self::PatternStart => "Pattern Start",
        };
        format!("{keyword}\t{}", hms(self.get(t)))
    }
}

fn id(token: &str) -> String {
    if token.chars().any(char::is_whitespace) || token.contains(';') {
        format!("\"{token}\"")
    } else {
        token.to_owned()
    }
}

fn hms(seconds: u64) -> String {
    format!(
        "{}:{:02}:{:02}",
        seconds / 3_600,
        (seconds / 60) % 60,
        seconds % 60
    )
}

/// Write the canonical EPANET `.inp` text of a network.
///
/// # Panics
/// Never: writing to a `String` cannot fail.
#[must_use]
#[allow(clippy::too_many_lines)] // one block per section
pub fn write_inp(net: &WaterNetwork) -> String {
    let mut s = String::new();
    let w = &mut s;
    w.push_str("[TITLE]\n");
    for line in &net.title {
        writeln!(w, "{line}").unwrap();
    }

    w.push_str("\n[JUNCTIONS]\n;ID\tElev\tDemand\tPattern\n");
    let mut demand_rows = Vec::new();
    for j in &net.junctions {
        match j.demands.as_slice() {
            [] => writeln!(w, "{}\t{}", id(&j.id), j.elevation).unwrap(),
            [d] if d.category.is_none() => {
                write!(w, "{}\t{}\t{}", id(&j.id), j.elevation, d.base).unwrap();
                if let Some(p) = &d.pattern {
                    write!(w, "\t{}", id(p)).unwrap();
                }
                w.push('\n');
            }
            many => {
                writeln!(w, "{}\t{}", id(&j.id), j.elevation).unwrap();
                demand_rows.extend(many.iter().map(|d| (&j.id, d)));
            }
        }
    }

    w.push_str("\n[RESERVOIRS]\n;ID\tHead\tPattern\n");
    for r in &net.reservoirs {
        write!(w, "{}\t{}", id(&r.id), r.head).unwrap();
        if let Some(p) = &r.head_pattern {
            write!(w, "\t{}", id(p)).unwrap();
        }
        w.push('\n');
    }

    w.push_str("\n[TANKS]\n;ID\tElev\tInitLvl\tMinLvl\tMaxLvl\tDiam\tMinVol\tVolCurve\tOverflow\n");
    for t in &net.tanks {
        write!(
            w,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}",
            id(&t.id),
            t.elevation,
            t.initial_level,
            t.min_level,
            t.max_level,
            t.diameter,
            t.min_volume
        )
        .unwrap();
        if t.volume_curve.is_some() || t.overflow.is_some() {
            write!(
                w,
                "\t{}",
                t.volume_curve.as_deref().map_or_else(|| "*".to_owned(), id)
            )
            .unwrap();
        }
        if let Some(o) = t.overflow {
            write!(w, "\t{}", if o { "YES" } else { "NO" }).unwrap();
        }
        w.push('\n');
    }

    w.push_str("\n[PIPES]\n;ID\tNode1\tNode2\tLength\tDiam\tRoughness\tMinorLoss\tStatus\n");
    for p in &net.pipes {
        writeln!(
            w,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            id(&p.id),
            id(&p.node1),
            id(&p.node2),
            p.length,
            p.diameter,
            p.roughness,
            p.minor_loss,
            p.status.keyword()
        )
        .unwrap();
    }

    w.push_str("\n[PUMPS]\n;ID\tNode1\tNode2\tParameters\n");
    for p in &net.pumps {
        write!(w, "{}\t{}\t{}", id(&p.id), id(&p.node1), id(&p.node2)).unwrap();
        match &p.characteristic {
            PumpCharacteristic::HeadCurve(c) => write!(w, "\tHEAD {}", id(c)).unwrap(),
            PumpCharacteristic::Power(v) => write!(w, "\tPOWER {v}").unwrap(),
        }
        if let Some(v) = p.speed {
            write!(w, "\tSPEED {v}").unwrap();
        }
        if let Some(pat) = &p.speed_pattern {
            write!(w, "\tPATTERN {}", id(pat)).unwrap();
        }
        w.push('\n');
    }

    w.push_str("\n[VALVES]\n;ID\tNode1\tNode2\tDiam\tType\tSetting\tMinorLoss\n");
    for v in &net.valves {
        let setting = match &v.setting {
            ValveSetting::Value(x) => x.to_string(),
            ValveSetting::Curve(c) => id(c),
        };
        writeln!(
            w,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}",
            id(&v.id),
            id(&v.node1),
            id(&v.node2),
            v.diameter,
            v.kind.keyword(),
            setting,
            v.minor_loss
        )
        .unwrap();
    }

    w.push_str("\n[DEMANDS]\n;Junction\tDemand\tPattern\tCategory\n");
    for (j, d) in demand_rows {
        write!(w, "{}\t{}", id(j), d.base).unwrap();
        if let Some(p) = &d.pattern {
            write!(w, "\t{}", id(p)).unwrap();
        }
        // EPANET reads the trailing comment as the category.
        if let Some(c) = &d.category {
            write!(w, "\t;{c}").unwrap();
        }
        w.push('\n');
    }

    w.push_str("\n[STATUS]\n;ID\tStatus/Setting\n");
    for (link, value) in &net.status {
        match value {
            StatusOverride::Status(st) => writeln!(w, "{}\t{}", id(link), st.keyword()).unwrap(),
            StatusOverride::Setting(x) => writeln!(w, "{}\t{x}", id(link)).unwrap(),
        }
    }

    w.push_str("\n[PATTERNS]\n;ID\tMultipliers\n");
    for p in &net.patterns {
        if p.multipliers.is_empty() {
            writeln!(w, "{}", id(&p.id)).unwrap();
        }
        for chunk in p.multipliers.chunks(6) {
            write!(w, "{}", id(&p.id)).unwrap();
            for m in chunk {
                write!(w, "\t{m}").unwrap();
            }
            w.push('\n');
        }
    }

    w.push_str("\n[CURVES]\n;ID\tX-Value\tY-Value\n");
    for c in &net.curves {
        if let Some(kind) = &c.kind {
            writeln!(w, ";{kind}:").unwrap();
        }
        for (x, y) in &c.points {
            writeln!(w, "{}\t{x}\t{y}", id(&c.id)).unwrap();
        }
    }

    w.push_str("\n[EMITTERS]\n;Junction\tCoefficient\n");
    for j in &net.junctions {
        if let Some(k) = j.emitter_coefficient {
            writeln!(w, "{}\t{k}", id(&j.id)).unwrap();
        }
    }

    for section in &net.retained {
        writeln!(w, "\n[{}]", section.name).unwrap();
        for line in &section.lines {
            writeln!(w, "{line}").unwrap();
        }
    }

    // The stated lines, each verbatim while it still agrees with its typed
    // field and rewritten from the field once that was edited; then every
    // typed value the source did not state, where it differs from EPANET's
    // default. An edit to a typed option or time is never lost to its stale
    // source line.
    w.push_str("\n[OPTIONS]\n");
    let mut stated = Vec::new();
    for (k, v) in &net.options_raw {
        match OptionField::of(k, v) {
            Some(f) => {
                stated.push(f);
                if f.holds(&net.options, v) {
                    writeln!(w, "{k}\t{v}").unwrap();
                } else if let Some(line) = f.line(&net.options) {
                    writeln!(w, "{line}").unwrap();
                }
            }
            None => writeln!(w, "{k}\t{v}").unwrap(),
        }
    }
    for f in OptionField::ALL {
        if !stated.contains(&f)
            && f.differs_from_default(&net.options)
            && let Some(line) = f.line(&net.options)
        {
            writeln!(w, "{line}").unwrap();
        }
    }

    w.push_str("\n[TIMES]\n");
    let mut stated = Vec::new();
    for (k, v) in &net.times_raw {
        match TimeField::of(k, v) {
            Some(f) => {
                stated.push(f);
                if f.holds(&net.times, v) {
                    writeln!(w, "{k}\t{v}").unwrap();
                } else {
                    writeln!(w, "{}", f.line(&net.times)).unwrap();
                }
            }
            None => writeln!(w, "{k}\t{v}").unwrap(),
        }
    }
    for f in TimeField::ALL {
        if !stated.contains(&f) && f.get(&net.times) != f.get(&crate::model::TimeOptions::default())
        {
            writeln!(w, "{}", f.line(&net.times)).unwrap();
        }
    }

    w.push_str("\n[COORDINATES]\n;Node\tX-Coord\tY-Coord\n");
    for (n, x, y) in &net.coordinates {
        writeln!(w, "{}\t{x}\t{y}", id(n)).unwrap();
    }
    w.push_str("\n[VERTICES]\n;Link\tX-Coord\tY-Coord\n");
    for (l, x, y) in &net.vertices {
        writeln!(w, "{}\t{x}\t{y}", id(l)).unwrap();
    }
    w.push_str("\n[END]\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        let t = |s: &str| parse_duration(&tokenize(s));
        assert_eq!(t("24:00"), Some(86_400));
        assert_eq!(t("1:30:15"), Some(5_415));
        assert_eq!(t("2"), Some(7_200));
        assert_eq!(t("15 MIN"), Some(900));
        assert_eq!(t("30 sec"), Some(30));
        assert_eq!(t("1 days"), Some(86_400));
        assert_eq!(t("12 am"), None);
    }

    #[test]
    fn quoted_ids() {
        assert_eq!(
            tokenize("\"Pipe 1\" a  b\t3"),
            vec!["Pipe 1", "a", "b", "3"]
        );
        assert_eq!(id("Pipe 1"), "\"Pipe 1\"");
        assert_eq!(id("P1"), "P1");
    }
}

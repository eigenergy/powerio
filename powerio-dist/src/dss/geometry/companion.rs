//! Neutral assignments from an explicitly supplied OpenDSS feeder.
use std::collections::BTreeMap;

use super::{Wire, definition, spacing, timeline, wire};
use crate::dss::{DssReadLimits, lex::Value, line, raw::RawDss};
use crate::{DiagnosticSeverity, Error};
use powerio_core::Source;

pub(crate) struct Companion {
    raw: RawDss,
    lines: BTreeMap<String, Result<line::State, String>>,
}

/// One RAVENS line with a missing neutral. The phase records are in position order.
pub(crate) struct Segment<'a> {
    pub name: &'a str,
    pub spacing: &'a str,
    pub ends: [&'a str; 2],
    pub length_m: f64,
    pub phases: Vec<(u64, i32, Option<&'a str>)>,
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

impl Segment<'_> {
    fn matches_line(&self, line: &line::State) -> bool {
        line.enabled
            && !line.is_switch
            && self.phases.len() == line.n
            && line
                .physical_length()
                .is_some_and(|m| close(m, self.length_m))
            && line.bus.iter().zip(self.ends).all(|(bus, end)| {
                let bus = Value::new(bus).to_bus_spec();
                bus.name.eq_ignore_ascii_case(end)
                    && bus.nodes.len() <= line.n
                    && self
                        .phases
                        .iter()
                        .enumerate()
                        .all(|(i, &(sequence, phase, _))| {
                            sequence == (i + 1) as u64
                                && bus.nodes.get(i).copied().map_or_else(
                                    || usize::try_from(phase) == Ok(i + 1),
                                    |node| node == phase,
                                )
                        })
            })
    }
}

impl Companion {
    pub fn read(source: &Source, limits: DssReadLimits) -> crate::Result<Self> {
        let raw = crate::dss::raw::parse_raw_from_source(source, limits)?;
        if let Some(error) = raw
            .diagnostics
            .iter()
            .find(|d| d.severity() == DiagnosticSeverity::Error)
        {
            return Err(Error::FormatRead {
                format: "OpenDSS companion",
                message: format!("{}: {}", error.code(), error.message()),
            });
        }
        let lines = timeline::resolve(&raw)
            .into_iter()
            .map(|(object, state)| (raw.objects[object].name.to_ascii_lowercase(), state))
            .collect();
        Ok(Self { raw, lines })
    }

    /// Match both terminals, the phase order, length, spacing and every position
    /// before reading the wire assigned to each missing, reduced neutral.
    pub fn neutrals(
        &self,
        segment: &Segment<'_>,
        positions: &BTreeMap<u32, (f64, f64)>,
        missing: &[u32],
    ) -> Result<Vec<(String, Wire)>, String> {
        let line = self
            .lines
            .get(&segment.name.to_ascii_lowercase())
            .ok_or_else(|| format!("OpenDSS companion has no line {}", segment.name))?
            .as_ref()
            .map_err(|e| format!("OpenDSS companion line {}: {e}", segment.name))?;
        let mismatch = |what: &str| {
            format!(
                "OpenDSS companion line {} does not match the RAVENS {what}",
                segment.name
            )
        };
        let n = segment.phases.len();
        if !segment.matches_line(line) {
            return Err(mismatch("endpoints, phase order, length or status"));
        }
        let raw = &self.raw;
        let mut budget = 1_usize << 22;
        let (object, slots): (_, Vec<_>) = if let Some(object) = line.geometry {
            let geometry = definition::resolve(raw, raw.line_snapshot(object))?;
            if !geometry.reduce || geometry.phases != n {
                return Err(mismatch("neutral reduction"));
            }
            (
                object,
                geometry
                    .conductors
                    .iter()
                    .map(|c| {
                        let meters = wire::meters(c.units.unwrap_or(0));
                        (c.wire, c.x * meters, c.height * meters)
                    })
                    .collect(),
            )
        } else if let Some(binding) = &line.spacing {
            let object = binding.object;
            let spacing =
                spacing::resolve_with_budget(raw, raw.line_snapshot(object), &mut budget)?;
            if spacing.phases != n || spacing.x.len() != binding.conductors.len() {
                return Err(mismatch("spacing or phase count"));
            }
            let meters = wire::meters(spacing.units);
            (
                object,
                binding
                    .conductors
                    .iter()
                    .zip(spacing.x.iter().zip(&spacing.height))
                    .map(|(wire, (x, y))| (*wire, x * meters, y * meters))
                    .collect(),
            )
        } else {
            return Err(mismatch("conductor geometry"));
        };
        if !raw.objects[object]
            .name
            .eq_ignore_ascii_case(segment.spacing)
            || positions.len() != slots.len()
            || missing.len() != slots.len().saturating_sub(n)
        {
            return Err(mismatch("spacing name or number of conductor positions"));
        }
        let mut neutrals = Vec::with_capacity(missing.len());
        for (i, (object, x, y)) in slots.into_iter().enumerate() {
            let number = (i + 1) as u32;
            let object = object
                .ok_or_else(|| format!("OpenDSS companion leaves conductor {number} unassigned"))?;
            let conductor = &raw.objects[object];
            if !positions
                .get(&number)
                .is_some_and(|&(px, py)| close(x, px) && close(y, py))
            {
                return Err(mismatch(&format!("coordinates of position {number}")));
            }
            if let Some((_, _, name)) = segment.phases.get(i) {
                if name.is_some_and(|s| !s.eq_ignore_ascii_case(&conductor.name)) {
                    return Err(mismatch(&format!("phase conductor at position {number}")));
                }
            } else {
                if !missing.contains(&number) {
                    return Err(mismatch("neutral positions"));
                }
                let properties =
                    wire::resolve_with_budget(raw, raw.line_snapshot(object), &mut budget)?;
                neutrals.push((conductor.name.clone(), properties.at(x, y)));
            }
        }
        Ok(neutrals)
    }
}

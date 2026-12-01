//! The `[CONTROLS]` section as typed data.
//!
//! The reader keeps `[CONTROLS]` verbatim in [`WaterNetwork::retained`], so a
//! write reproduces it line for line; [`WaterNetwork::controls`] reads those
//! lines into [`Control`]s on request. EPANET 2.2's simple controls:
//!
//! ```text
//! LINK id  OPEN | CLOSED | setting  IF NODE id  ABOVE | BELOW  value
//! LINK id  OPEN | CLOSED | setting  AT TIME  time
//! LINK id  OPEN | CLOSED | setting  AT CLOCKTIME  time  [AM | PM]
//! ```
//!
//! A node condition compares a tank's level (above its bottom, in length
//! units) or a junction's pressure (in pressure units); a setting is a pump
//! speed or a valve setting in the source's units. A `TIME` control acts
//! once, that long after the start; a `CLOCKTIME` control acts every day at
//! that time of day, against the network's `Start ClockTime`.
//! Rule-based controls (`[RULES]`) are not read here.

use powerio_core::Error;
use serde::{Deserialize, Serialize};

use crate::diagnostics::codes;
use crate::inp::parse_duration;
use crate::model::{LinkStatus, StatusOverride, WaterNetwork};

/// When a control acts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub enum ControlCondition {
    /// The node's level (a tank) or pressure (a junction) is above `value`.
    Above { node: String, value: f64 },
    /// The node's level or pressure is below `value`.
    Below { node: String, value: f64 },
    /// Once, this many seconds after the start.
    Time(u64),
    /// Every day at this many seconds after midnight.
    ClockTime(u64),
}

/// A simple control: set `link` to `action` when `condition` holds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct Control {
    pub link: String,
    /// `Status(Open | Closed)` or `Setting(x)`, as in `[STATUS]`.
    pub action: StatusOverride,
    pub condition: ControlCondition,
}

fn malformed(line: &str, why: &str) -> Error {
    Error::new(
        &codes::PARSE_INP_MALFORMED,
        format!("[CONTROLS] line `{line}`: {why}"),
    )
}

fn is(token: &str, keyword: &str) -> bool {
    token.eq_ignore_ascii_case(keyword)
}

/// A clock time: `h[:mm[:ss]]` with an optional `AM`/`PM`, as seconds after
/// midnight.
pub(crate) fn parse_clock(tokens: &[&str]) -> Option<u64> {
    let value = tokens.first()?;
    let owned = [(*value).to_owned()];
    let mut seconds = parse_duration(&owned)?;
    match tokens.get(1).map(|t| t.to_ascii_uppercase()).as_deref() {
        None => {}
        // EPANET's `hour()`: any time below 13 h; 12 to 12:59 AM is just
        // after midnight, 12 to 12:59 PM just after noon.
        Some("AM") => {
            if seconds >= 13 * 3_600 {
                return None;
            }
            if seconds >= 12 * 3_600 {
                seconds -= 12 * 3_600;
            }
        }
        Some("PM") => {
            if seconds >= 13 * 3_600 {
                return None;
            }
            if seconds < 12 * 3_600 {
                seconds += 12 * 3_600;
            }
        }
        Some(_) => return None,
    }
    Some(seconds % 86_400)
}

impl WaterNetwork {
    /// The simple controls of `[CONTROLS]`, in source order.
    ///
    /// # Errors
    /// A line that is not one of EPANET's three control forms.
    pub fn controls(&self) -> Result<Vec<Control>, Error> {
        let lines = self
            .retained
            .iter()
            .filter(|s| s.name == "CONTROLS")
            .flat_map(|s| &s.lines);
        let mut out = Vec::new();
        for line in lines {
            // Quoted IDs may hold spaces, as everywhere in the file.
            let owned = crate::inp::tokenize(line);
            let t: Vec<&str> = owned.iter().map(String::as_str).collect();
            if t.is_empty() {
                continue;
            }
            if t.len() < 5 || !is(t[0], "LINK") {
                return Err(malformed(line, "expected `LINK id status IF|AT ...`"));
            }
            let action = if is(t[2], "OPEN") {
                StatusOverride::Status(LinkStatus::Open)
            } else if is(t[2], "CLOSED") {
                StatusOverride::Status(LinkStatus::Closed)
            } else {
                StatusOverride::Setting(
                    t[2].parse::<f64>()
                        .map_err(|_| malformed(line, &format!("`{}` is no status", t[2])))?,
                )
            };
            let condition = if is(t[3], "IF") {
                if t.len() < 7 || !is(t[4], "NODE") {
                    return Err(malformed(line, "expected `IF NODE id ABOVE|BELOW value`"));
                }
                let node = t[5].to_owned();
                let value = t[7..]
                    .first()
                    .and_then(|v| v.parse::<f64>().ok())
                    .ok_or_else(|| malformed(line, "the value does not parse"))?;
                if is(t[6], "ABOVE") {
                    ControlCondition::Above { node, value }
                } else if is(t[6], "BELOW") {
                    ControlCondition::Below { node, value }
                } else {
                    return Err(malformed(line, "expected ABOVE or BELOW"));
                }
            } else if is(t[3], "AT") {
                let rest: Vec<String> = t[5..].iter().map(|s| (*s).to_owned()).collect();
                if is(t[4], "TIME") {
                    ControlCondition::Time(
                        parse_duration(&rest)
                            .ok_or_else(|| malformed(line, "the time does not parse"))?,
                    )
                } else if is(t[4], "CLOCKTIME") {
                    ControlCondition::ClockTime(
                        parse_clock(&t[5..])
                            .ok_or_else(|| malformed(line, "the clock time does not parse"))?,
                    )
                } else {
                    return Err(malformed(line, "expected TIME or CLOCKTIME"));
                }
            } else {
                return Err(malformed(line, "expected IF or AT"));
            };
            out.push(Control {
                link: t[1].to_owned(),
                action,
                condition,
            });
        }
        Ok(out)
    }

    /// The `Start ClockTime` of `[TIMES]`, as seconds after midnight
    /// (midnight when unstated or unreadable).
    #[must_use]
    pub fn start_clock_time(&self) -> u64 {
        self.times_raw
            .iter()
            .find_map(|(k, v)| {
                let mut words = v.split_whitespace();
                let first = words.next()?;
                (k.eq_ignore_ascii_case("START") && first.eq_ignore_ascii_case("CLOCKTIME"))
                    .then(|| parse_clock(&words.collect::<Vec<_>>()))
                    .flatten()
            })
            .unwrap_or(0)
    }
}

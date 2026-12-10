//! The `[BACKDROP]` section as typed data: the map's extent and the units
//! of the node coordinates.
//!
//! The reader keeps `[BACKDROP]` verbatim in [`WaterNetwork::retained`], so
//! a write reproduces it line for line; [`WaterNetwork::backdrop`] reads it
//! on request. EPANET 2.2's keywords:
//!
//! ```text
//! DIMENSIONS  x_lower_left  y_lower_left  x_upper_right  y_upper_right
//! UNITS       FEET | METERS | DEGREES | NONE
//! FILE        backdrop image file
//! OFFSET      x  y
//! ```
//!
//! The units are the only hint an `.inp` file gives about its coordinates.
//! `DEGREES` states longitude (X) and latitude (Y); `FEET` and `METERS`
//! state projected coordinates without naming the projection, which the
//! file has no way to say; `NONE` (the default) states arbitrary drawing
//! units.

use powerio_core::Error;
use serde::{Deserialize, Serialize};

use crate::diagnostics::codes;
use crate::model::WaterNetwork;

/// The units of a network's map coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub enum MapUnits {
    /// Arbitrary drawing units (EPANET's default).
    #[default]
    None,
    /// Projected coordinates in feet; the projection is not stated.
    Feet,
    /// Projected coordinates in metres; the projection is not stated.
    Meters,
    /// Longitude (X) and latitude (Y) in degrees.
    Degrees,
}

/// The `[BACKDROP]` section.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct Backdrop {
    /// Lower left and upper right corners of the map, `[x0, y0, x1, y1]`.
    pub dimensions: Option<[f64; 4]>,
    pub units: MapUnits,
    /// The backdrop image's file name, as stated.
    pub file: Option<String>,
    /// Where the backdrop image's lower left corner sits on the map.
    pub offset: Option<(f64, f64)>,
}

fn malformed(line: &str, why: &str) -> Error {
    Error::new(
        &codes::PARSE_INP_MALFORMED,
        format!("[BACKDROP] line `{line}`: {why}"),
    )
}

fn numbers<const N: usize>(line: &str, tokens: &[&str]) -> Result<[f64; N], Error> {
    if tokens.len() < N {
        return Err(malformed(line, &format!("expected {N} numbers")));
    }
    let mut out = [0.0; N];
    for (slot, token) in out.iter_mut().zip(tokens) {
        *slot = token
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or_else(|| malformed(line, &format!("`{token}` is not a number")))?;
    }
    Ok(out)
}

impl WaterNetwork {
    /// The `[BACKDROP]` section, or its defaults (no extent, `NONE` units)
    /// when the file has none.
    ///
    /// # Errors
    /// A malformed `DIMENSIONS` or `OFFSET` value, or units EPANET does not
    /// know.
    pub fn backdrop(&self) -> Result<Backdrop, Error> {
        let mut out = Backdrop::default();
        let lines = self
            .retained
            .iter()
            .filter(|s| s.name == "BACKDROP")
            .flat_map(|s| &s.lines);
        for line in lines {
            let owned = crate::inp::tokenize(line);
            let t: Vec<&str> = owned.iter().map(String::as_str).collect();
            let Some(key) = t.first() else { continue };
            let rest = &t[1..];
            match key.to_ascii_uppercase().as_str() {
                "DIMENSIONS" => out.dimensions = Some(numbers::<4>(line, rest)?),
                "UNITS" => {
                    out.units = match rest.first().map(|u| u.to_ascii_uppercase()).as_deref() {
                        None | Some("NONE") => MapUnits::None,
                        Some("FEET") => MapUnits::Feet,
                        Some("METERS" | "METRES") => MapUnits::Meters,
                        Some("DEGREES") => MapUnits::Degrees,
                        Some(other) => {
                            return Err(malformed(line, &format!("`{other}` are not map units")));
                        }
                    };
                }
                "FILE" => out.file = (!rest.is_empty()).then(|| rest.join(" ")),
                "OFFSET" => {
                    let [x, y] = numbers::<2>(line, rest)?;
                    out.offset = Some((x, y));
                }
                // EPANET ignores keywords it does not know here; so do we.
                _ => {}
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inp::read_inp;

    fn backdrop(section: &str) -> Result<Backdrop, Error> {
        let text = format!(
            "[JUNCTIONS]\nJ 0 0\n[RESERVOIRS]\nR 10\n[PIPES]\nP R J 10 100 100 0 Open\n{section}\n[END]\n"
        );
        read_inp(&text).unwrap().network.backdrop()
    }

    #[test]
    fn reads_every_keyword() {
        let b = backdrop(
            "[BACKDROP]\nDIMENSIONS 145.1 -19.4 146.9 -19.1\nUNITS Degrees\nFILE map image.png\nOFFSET 1.5 -2\n",
        )
        .unwrap();
        assert_eq!(b.dimensions, Some([145.1, -19.4, 146.9, -19.1]));
        assert_eq!(b.units, MapUnits::Degrees);
        assert_eq!(b.file.as_deref(), Some("map image.png"));
        assert_eq!(b.offset, Some((1.5, -2.0)));
    }

    #[test]
    fn defaults_without_the_section_or_a_value() {
        assert_eq!(backdrop("").unwrap(), Backdrop::default());
        let b = backdrop("[BACKDROP]\nUNITS\nFILE\n").unwrap();
        assert_eq!(b.units, MapUnits::None);
        assert_eq!(b.file, None);
        assert_eq!(
            backdrop("[BACKDROP]\nUNITS meters\n").unwrap().units,
            MapUnits::Meters
        );
    }

    #[test]
    fn rejects_unknown_units_and_bad_numbers() {
        assert!(backdrop("[BACKDROP]\nUNITS furlongs\n").is_err());
        assert!(backdrop("[BACKDROP]\nDIMENSIONS 0 0 1\n").is_err());
        assert!(backdrop("[BACKDROP]\nOFFSET x 0\n").is_err());
    }
}

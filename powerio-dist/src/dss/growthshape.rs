//! OpenDSS `GrowthShape` decoding (`npts`, `year`, `mult`, `csvfile`, `sngfile`, `dblfile`).

use std::sync::Arc;

use super::lex::{Value, VarMap};
use super::loadshape::{MAX_POINTS, array_with_precision, binary, csv};
use crate::profile::DistGrowthProfile;

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug, Default)]
pub(super) struct GrowthShapeRaw {
    n: usize,
    years: Option<Arc<[i32]>>,
    mult: Option<Arc<[f64]>>,
    error: Option<String>,
}

impl GrowthShapeRaw {
    pub fn property(
        &mut self,
        key: &str,
        value: &Value,
        vars: Option<&VarMap>,
        mut read: impl FnMut(&str) -> Result<Vec<u8>>,
    ) {
        if let Err(error) = self.assign(key, value, vars, &mut read) {
            self.error = Some(format!("{key}: {error}"));
        }
    }

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        clippy::cast_sign_loss
    )]
    fn assign(
        &mut self,
        key: &str,
        value: &Value,
        vars: Option<&VarMap>,
        read: &mut impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<()> {
        match key {
            "npts" => {
                let count = value
                    .to_f64(vars)
                    .map_err(|_| "invalid number".to_owned())?;
                if !(0.0..=MAX_POINTS as f64).contains(&count) {
                    return Err(format!("point count exceeds {MAX_POINTS}"));
                }
                self.n = count.round() as usize;
            }
            "year" => {
                let (mut vals, _) = array_with_precision(value, vars, self.n, read)?;
                if self.n > 0 && vals.len() > self.n {
                    vals.truncate(self.n);
                }
                let years = parse_years(&vals)?;
                self.years = Some(Arc::from(years));
            }
            "mult" => {
                let (mut vals, _) = array_with_precision(value, vars, self.n, read)?;
                self.n = self.n.min(vals.len());
                vals.truncate(self.n);
                self.mult = Some(Arc::from(vals));
            }
            "csvfile" => {
                let bytes = read(&value.text)?;
                let text = std::str::from_utf8(&bytes).map_err(|_| "CSV is not UTF-8")?;
                let yrs_f = csv(text, self.n, 1, false, vars)?;
                let mult = csv(text, self.n, 2, false, vars)?;
                if yrs_f.len() != mult.len() {
                    return Err("mismatched year/mult rows in GrowthShape CSV".into());
                }
                self.n = mult.len();
                self.years = Some(Arc::from(parse_years(&yrs_f)?));
                self.mult = Some(Arc::from(mult));
            }
            "dblfile" | "sngfile" => {
                let bytes = read(&value.text)?;
                let all = binary(&bytes, key, self.n * 2)?;
                if all.len() % 2 != 0 {
                    return Err("incomplete year/mult pair in GrowthShape binary file".into());
                }
                let yrs_f = all.iter().copied().step_by(2).collect::<Vec<_>>();
                let mult = all.into_iter().skip(1).step_by(2).collect::<Vec<_>>();
                self.n = mult.len();
                self.years = Some(Arc::from(parse_years(&yrs_f)?));
                self.mult = Some(Arc::from(mult));
            }
            _ => return Err(format!("GrowthShape property {key} is not qualified")),
        }
        Ok(())
    }

    pub fn make_like(&mut self, source: &Self) {
        self.n = source.n;
        self.years.clone_from(&source.years);
        self.mult.clone_from(&source.mult);
        self.error.clone_from(&source.error);
    }

    pub fn to_profile(&self, name: &str) -> Result<DistGrowthProfile> {
        if let Some(ref err) = self.error {
            return Err(err.clone());
        }
        if self.n == 0 {
            return Err("GrowthShape declares zero points".into());
        }
        let years = self
            .years
            .as_ref()
            .ok_or_else(|| "GrowthShape omits year array".to_owned())?;
        let mult = self
            .mult
            .as_ref()
            .ok_or_else(|| "GrowthShape omits mult array".to_owned())?;
        if years.len() < self.n || mult.len() < self.n {
            return Err("point count exceeds allocated GrowthShape data".into());
        }
        let y_arc = if years.len() == self.n {
            Arc::clone(years)
        } else {
            Arc::from(&years[..self.n])
        };
        let m_arc = if mult.len() == self.n {
            Arc::clone(mult)
        } else {
            Arc::from(&mult[..self.n])
        };
        DistGrowthProfile::new(name, y_arc, m_arc).map_err(|e| e.to_string())
    }
}

#[allow(clippy::cast_possible_truncation)]
fn parse_years(vals: &[f64]) -> Result<Vec<i32>> {
    vals.iter()
        .map(|&v| {
            if !v.is_finite() || v < 1.0 || v > f64::from(i32::MAX) || (v - v.round()).abs() > 1e-9
            {
                return Err(format!("invalid GrowthShape year `{v}`"));
            }
            Ok(v.round() as i32)
        })
        .collect()
}

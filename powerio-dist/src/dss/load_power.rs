//! Native nominal Load power state (`kw`, `kvar`, `pf`, `kva`), including
//! `UseActual` assignment side effects.

use super::defaults::load;
use super::lex::{Value, VarMap};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum LoadPowerSpec {
    /// `kW` and `PF` (`LoadSpecType = 0`).
    #[default]
    KwPf,
    /// `kW` and `kvar` (`LoadSpecType = 1`).
    KwKvar,
    /// `kVA` and `PF` (`LoadSpecType = 2`).
    KvaPf,
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "native specification flags and independent source provenance"
)]
#[derive(Clone, Debug)]
pub(super) struct LoadPower {
    pub kw: f64,
    pub kvar: f64,
    pub kva: f64,
    pub pf: f64,
    pub spec: LoadPowerSpec,
    pub spec_kvar: bool,
    pub kw_written: bool,
    pub pf_written: bool,
    pub pf_specified: bool,
}

impl Default for LoadPower {
    fn default() -> Self {
        let mut value = Self {
            kw: load::KW,
            kvar: 0.0,
            kva: 0.0,
            pf: load::PF,
            spec: LoadPowerSpec::KwPf,
            spec_kvar: false,
            kw_written: false,
            pf_written: false,
            pf_specified: false,
        };
        value.finish();
        value
    }
}

impl LoadPower {
    pub fn property(&mut self, key: &str, value: &Value, vars: Option<&VarMap>) {
        let Ok(value) = value.to_f64(vars) else {
            return;
        };
        match key {
            "kw" => {
                self.kw = value;
                self.spec = LoadPowerSpec::KwPf;
                self.spec_kvar = false;
                self.kw_written = true;
            }
            "kvar" => {
                self.kvar = value;
                self.spec = LoadPowerSpec::KwKvar;
                self.spec_kvar = true;
                self.pf_specified = false;
            }
            "kva" => {
                self.kva = value;
                self.spec = LoadPowerSpec::KvaPf;
                self.spec_kvar = false;
                self.kw_written = true;
            }
            "pf" => {
                self.pf = value;
                self.pf_written = true;
                self.pf_specified = true;
            }
            _ => {}
        }
    }

    pub fn actual(&mut self, p: f64, q: f64) {
        self.kw = p;
        self.kvar = q;
        self.spec_kvar = !self.pf_specified;
        self.spec = if self.spec_kvar {
            LoadPowerSpec::KwKvar
        } else {
            LoadPowerSpec::KwPf
        };
        self.kw_written = true;
    }

    pub fn make_like(&mut self, source: &Self) {
        // Native Load.MakeLike copies nominal powers/specification, but leaves
        // the target's PFSpecified flag intact (including a fresh false flag).
        let specified = self.pf_specified;
        *self = source.clone();
        self.pf_specified = specified;
    }

    pub fn finish(&mut self) {
        match self.spec {
            LoadPowerSpec::KwKvar => {
                let kva = self.kw.hypot(self.kvar);
                self.kva = kva;
                if kva > 0.0 {
                    self.pf = self.kw / kva;
                    if self.kw * self.kvar < 0.0 {
                        self.pf = -self.pf;
                    }
                }
            }
            LoadPowerSpec::KvaPf => {
                self.kw = self.kva * self.pf.abs();
                self.kvar = self.kw
                    * crate::electrical::calc_reactive_ratio(
                        self.pf,
                        crate::electrical::ReactiveRatioForm::OpenDss,
                    );
            }
            LoadPowerSpec::KwPf => {
                self.kvar = self.kw
                    * crate::electrical::calc_reactive_ratio(
                        self.pf,
                        crate::electrical::ReactiveRatioForm::OpenDss,
                    );
                self.kva = self.kw.hypot(self.kvar);
            }
        }
    }
}

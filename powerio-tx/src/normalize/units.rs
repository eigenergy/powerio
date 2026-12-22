//! Both directions of the balanced network's unit conversion. Filtering,
//! bus selection and tap canonicalization belong only to normalization.
use super::{DEG_TO_RAD, GEN_PU_KEYS, RAD_TO_DEG, cost_from_pu, scale_coeffs_to_pu};
use crate::Result;
use crate::network::{
    BalancedNetwork, Branch, GEN_EXTRA_KEYS, GenCost, Generator, Hvdc, Load, LoadVoltageModel,
    Shunt, SourceFormat, StaticVarCompensator, Storage, Switch, Transformer3W, TransformerControl,
    TransformerControlMode,
};
use std::borrow::Cow;
use std::sync::Arc;

#[derive(Clone, Copy)]
pub(super) enum UnitChange {
    ToPerUnit(f64),
    ToPhysical(f64),
    Unchanged,
}

impl UnitChange {
    /// Filtering and requested repairs still run on a normalized input.
    pub(super) fn normalizing(net: &BalancedNetwork) -> Self {
        if net.is_normalized() {
            Self::Unchanged
        } else {
            Self::ToPerUnit(net.base_mva())
        }
    }

    pub(super) fn angle(self, value: &mut f64) {
        match self {
            Self::ToPerUnit(_) => *value *= DEG_TO_RAD,
            Self::ToPhysical(_) => *value *= RAD_TO_DEG,
            Self::Unchanged => {}
        }
    }

    fn power(self, value: &mut f64) {
        match self {
            Self::ToPerUnit(base) => *value /= base,
            Self::ToPhysical(base) => *value *= base,
            Self::Unchanged => {}
        }
    }

    fn rating(self, value: &mut f64) -> Result<()> {
        let scale = match self {
            Self::ToPerUnit(base) => 1.0 / base,
            Self::ToPhysical(base) => base,
            Self::Unchanged => 1.0,
        };
        *value = crate::thermal_limit::scaled(*value, scale)?;
        Ok(())
    }

    fn cost(self, cost: &mut Option<GenCost>) {
        let Some(c) = cost else {
            return;
        };
        match self {
            Self::ToPerUnit(base) => scale_coeffs_to_pu(&mut c.coeffs, c.ncost, c.model, base),
            Self::ToPhysical(base) => c.coeffs = cost_from_pu(&c.coeffs, c.model, base),
            Self::Unchanged => {}
        }
    }

    pub(super) fn control(self, control: &mut TransformerControl) {
        // Siemens defines RMA/RMI as phase shift angles only for |COD| 3 and 5.
        // The values are unused for |COD| 0 and 4, so Fixed and DcLineQuantity
        // retain their source values instead of assigning units they do not have.
        if matches!(
            control.mode,
            TransformerControlMode::ActiveFlow | TransformerControlMode::AsymmetricActiveFlow
        ) {
            self.angle(&mut control.tap_min);
            self.angle(&mut control.tap_max);
        }
        // Siemens defines VMA/VMI as Mvar for |COD| 2 and MW for |COD| 3 and 5.
        // They are unused for |COD| 0 and 4.
        if matches!(
            control.mode,
            TransformerControlMode::ReactiveFlow
                | TransformerControlMode::ActiveFlow
                | TransformerControlMode::AsymmetricActiveFlow
        ) {
            self.power(&mut control.band_min);
            self.power(&mut control.band_max);
        }
        if let Some(angle) = &mut control.winding_connection_angle {
            self.angle(angle);
        }
    }

    pub(super) fn load(self, l: &mut Load) {
        self.power(&mut l.p);
        self.power(&mut l.q);
        match &mut l.voltage_model {
            None | Some(LoadVoltageModel::ConstantPower) => {}
            Some(LoadVoltageModel::Zip {
                p_constant_power,
                q_constant_power,
                p_constant_current,
                q_constant_current,
                p_constant_impedance,
                q_constant_impedance,
                ..
            }) => {
                for v in [
                    p_constant_power,
                    q_constant_power,
                    p_constant_current,
                    q_constant_current,
                    p_constant_impedance,
                    q_constant_impedance,
                ] {
                    self.power(v);
                }
            }
            Some(LoadVoltageModel::Exponential { p, q, .. }) => {
                self.power(p);
                self.power(q);
            }
        }
    }

    pub(super) fn shunt(self, s: &mut Shunt) {
        self.power(&mut s.g);
        self.power(&mut s.b);
        if let Some(control) = &mut s.control {
            for block in &mut control.blocks {
                self.power(&mut block.g);
                self.power(&mut block.b);
            }
        }
    }

    pub(super) fn compensator(self, s: &mut StaticVarCompensator) {
        self.power(&mut s.p);
        self.power(&mut s.q);
    }

    pub(super) fn branch(self, b: &mut Branch) -> Result<()> {
        self.rating(&mut b.rate_a)?;
        self.rating(&mut b.rate_b)?;
        self.rating(&mut b.rate_c)?;
        for set in &mut b.rating_sets {
            self.rating(&mut set.rate_mva)?;
        }
        self.angle(&mut b.shift);
        self.angle(&mut b.angmin);
        self.angle(&mut b.angmax);
        if let Some(s) = &mut b.solution {
            for value in [&mut s.pf, &mut s.qf, &mut s.pt, &mut s.qt] {
                self.power(value);
            }
        }
        if let Some(control) = &mut b.control {
            self.control(control);
        }
        Ok(())
    }

    pub(super) fn generator(self, g: &mut Generator) {
        for value in [
            &mut g.pg,
            &mut g.qg,
            &mut g.pmax,
            &mut g.pmin,
            &mut g.qmax,
            &mut g.qmin,
        ] {
            self.power(value);
        }
        self.cost(&mut g.cost);
        for (cap, key) in g.caps.iter_mut().zip(GEN_EXTRA_KEYS) {
            if GEN_PU_KEYS.contains(&key)
                && let Some(value) = cap
            {
                self.power(value);
            }
        }
    }

    pub(super) fn switch(self, s: &mut Switch) {
        for value in [
            &mut s.thermal_rating,
            &mut s.pf,
            &mut s.qf,
            &mut s.pt,
            &mut s.qt,
        ]
        .into_iter()
        .flatten()
        {
            self.power(value);
        }
    }

    pub(super) fn storage(self, s: &mut Storage) {
        // PowerModels leaves ps and qs in their physical units.
        for value in [
            &mut s.energy,
            &mut s.energy_rating,
            &mut s.charge_rating,
            &mut s.discharge_rating,
            &mut s.thermal_rating,
            &mut s.qmin,
            &mut s.qmax,
            &mut s.p_loss,
            &mut s.q_loss,
        ] {
            self.power(value);
        }
    }

    pub(super) fn hvdc(self, h: &mut Hvdc) {
        // Keep aggregate pmin and pmax in MW. The adapter owns terminal signs.
        for value in [
            &mut h.pf,
            &mut h.pt,
            &mut h.qf,
            &mut h.qt,
            &mut h.qminf,
            &mut h.qmaxf,
            &mut h.qmint,
            &mut h.qmaxt,
            &mut h.loss0,
        ] {
            self.power(value);
        }
        self.cost(&mut h.cost);
    }

    pub(super) fn transformer(self, t: &mut Transformer3W) -> Result<()> {
        self.angle(&mut t.star_va);
        for w in &mut t.windings {
            self.angle(&mut w.shift);
            self.rating(&mut w.rate_a)?;
            self.rating(&mut w.rate_b)?;
            self.rating(&mut w.rate_c)?;
            if let Some(control) = &mut w.control {
                self.control(control);
            }
        }
        for winding in 0..3 {
            let mut sets = t.winding_rating_sets(winding);
            for set in &mut sets {
                self.rating(&mut set.rate_mva)?;
            }
            t.set_winding_rating_sets(winding, sets);
        }
        Ok(())
    }
}

impl BalancedNetwork {
    /// Physical quantities for fresh exchange writers. Preserve the selected
    /// rows and their order, including any edits made after normalization.
    pub(crate) fn physical_for_emission(&self) -> Result<Cow<'_, Self>> {
        if !self.is_normalized() {
            return Ok(Cow::Borrowed(self));
        }
        self.check_base_mva()?;
        let units = UnitChange::ToPhysical(self.base_mva());
        let mut physical = self.clone();
        // A unit conversion preserves source omission metadata. The public
        // edit accessors deliberately discard that metadata.
        let tables = physical.tables_mut();
        tables.source_format = SourceFormat::InMemory;
        for bus in Arc::make_mut(&mut tables.buses) {
            units.angle(&mut bus.va);
        }
        for load in Arc::make_mut(&mut tables.loads) {
            units.load(load);
        }
        for shunt in Arc::make_mut(&mut tables.shunts) {
            units.shunt(shunt);
        }
        for svc in Arc::make_mut(&mut tables.static_var_compensators) {
            units.compensator(svc);
        }
        for branch in Arc::make_mut(&mut tables.branches) {
            units.branch(branch)?;
        }
        for switch in Arc::make_mut(&mut tables.switches) {
            units.switch(switch);
        }
        for generator in Arc::make_mut(&mut tables.generators) {
            units.generator(generator);
        }
        for storage in Arc::make_mut(&mut tables.storage) {
            units.storage(storage);
        }
        for link in Arc::make_mut(&mut tables.hvdc) {
            units.hvdc(link);
        }
        for transformer in Arc::make_mut(&mut tables.transformers_3w) {
            units.transformer(transformer)?;
        }
        Ok(Cow::Owned(physical))
    }
}

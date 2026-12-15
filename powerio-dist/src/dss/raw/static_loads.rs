//! Apply static loadshape effects and sequential simulation bindings at
//! reference assignment time, not at EOF.

use super::{C, Executor, Loader, RawDss, RawProp, VarMap};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::dss) enum RawLoadStatus {
    #[default]
    Variable,
    Fixed,
    Exempt,
}

#[derive(Clone, Debug)]
pub(in crate::dss) struct RawLoadSimBinding {
    pub daily: Option<String>,
    pub yearly: Option<String>,
    pub duty: Option<String>,
    pub growth: Option<String>,
    pub status: RawLoadStatus,
    pub enabled: bool,
    pub invalid_reference: Option<String>,
}

impl Default for RawLoadSimBinding {
    fn default() -> Self {
        Self {
            daily: None,
            yearly: None,
            duty: None,
            growth: None,
            status: RawLoadStatus::Variable,
            enabled: true,
            invalid_reference: None,
        }
    }
}

impl RawLoadSimBinding {
    pub fn make_like(&mut self, source: &Self) {
        self.daily.clone_from(&source.daily);
        self.yearly.clone_from(&source.yearly);
        self.duty.clone_from(&source.duty);
        self.growth.clone_from(&source.growth);
        self.status = source.status;
        self.enabled = true;
        if self.invalid_reference.is_none() {
            self.invalid_reference.clone_from(&source.invalid_reference);
        }
    }
}

impl RawDss {
    pub(in crate::dss) fn load_power(
        &self,
        name: &str,
    ) -> Option<&super::super::load_power::LoadPower> {
        self.index
            .get(&("load".into(), name.to_ascii_lowercase()))
            .and_then(|index| self.load_powers.get(index))
    }

    pub(in crate::dss) fn load_sim_binding(&self, name: &str) -> Option<&RawLoadSimBinding> {
        self.index
            .get(&("load".into(), name.to_ascii_lowercase()))
            .and_then(|index| self.load_sim.get(index))
    }

    pub(in crate::dss) fn load_shape(&self, name: &str) -> Option<&super::super::loadshape::Shape> {
        self.index
            .get(&("loadshape".into(), name.to_ascii_lowercase()))
            .and_then(|index| self.load_shapes.get(index))
    }

    pub(in crate::dss) fn growth_shape(
        &self,
        name: &str,
    ) -> Option<&super::super::growthshape::GrowthShapeRaw> {
        self.index
            .get(&("growthshape".into(), name.to_ascii_lowercase()))
            .and_then(|index| self.growth_shapes.get(index))
    }
}

impl<L: Loader> Executor<'_, L> {
    pub(super) fn static_load_property(
        &mut self,
        index: usize,
        prop: &RawProp,
        vars: Option<&VarMap>,
        ctx: &dyn Fn(String) -> String,
    ) {
        let key = prop.name.as_deref().unwrap_or("");
        match self.raw.objects[index].class.as_str() {
            "loadshape" => {
                let mut shape = self.raw.load_shapes.remove(&index).unwrap_or_default();
                shape.property(key, &prop.value, vars, |name| {
                    self.profile_bytes("loadshape", name, ctx)
                });
                self.raw.load_shapes.insert(index, shape);
            }
            "growthshape" => {
                let mut shape = self.raw.growth_shapes.remove(&index).unwrap_or_default();
                shape.property(key, &prop.value, vars, |name| {
                    self.profile_bytes("growthshape", name, ctx)
                });
                self.raw.growth_shapes.insert(index, shape);
            }
            "load" => {
                self.record_load_sim_property(index, key, &prop.value.text, ctx);
                if matches!(key, "daily" | "yearly" | "duty") {
                    // Native LoadShape.Find never binds the reserved none name.
                    if prop.value.text.eq_ignore_ascii_case("none") {
                        return;
                    }
                    let shape = self
                        .raw
                        .index
                        .get(&("loadshape".into(), prop.value.text.to_ascii_lowercase()))
                        .and_then(|index| self.raw.load_shapes.get(index));
                    if let Some(shape) = shape.filter(|shape| shape.use_actual) {
                        match shape.actual_power() {
                            Ok((p, q)) => {
                                self.raw.load_powers.entry(index).or_default().actual(p, q);
                            }
                            Err(error) => self.raw.warn(
                                &C::READ_DSS_LOADSHAPE_UNRESOLVED,
                                ctx(format!(
                                    "load {}: UseActual {key}={} cannot be materialized: {error}",
                                    self.raw.objects[index].name, prop.value.text
                                )),
                            ),
                        }
                    }
                } else {
                    self.raw
                        .load_powers
                        .entry(index)
                        .or_default()
                        .property(key, &prop.value, vars);
                }
            }
            _ => {}
        }
    }

    fn record_load_sim_property(
        &mut self,
        index: usize,
        key: &str,
        raw_text: &str,
        ctx: &dyn Fn(String) -> String,
    ) {
        let trimmed = raw_text.trim();
        match key {
            "daily" | "yearly" | "duty" => {
                if trimmed.is_empty() {
                    // Empty assignment (`daily=""` or `daily=[]`) is ignored by OpenDSS LoadEdit.
                    return;
                }
                let lower = trimmed.to_ascii_lowercase();
                let exists = lower != "none"
                    && (lower == "default"
                        || self
                            .raw
                            .index
                            .contains_key(&("loadshape".into(), lower.clone())));
                let load_name = self.raw.objects[index].name.clone();
                let entry = self.raw.load_sim.entry(index).or_default();
                if !exists && entry.invalid_reference.is_none() {
                    entry.invalid_reference = Some(ctx(format!(
                        "load `{load_name}`: {key} references missing LoadShape `{trimmed}` at assignment (native error 401)"
                    )));
                }
                // DSS C-API 0.14.5 stores the failed lookup (nil) before it
                // raises error 401, so a missing reference clears the binding.
                let shape = exists.then_some(lower);
                match key {
                    "daily" => {
                        // Daily seeds Yearly only while no Yearly shape is
                        // bound (`YearlyShapeObj = nil`), whether that shape
                        // was written or inherited from an earlier `daily=`.
                        if entry.yearly.is_none() {
                            entry.yearly.clone_from(&shape);
                        }
                        entry.daily = shape;
                    }
                    "yearly" => entry.yearly = shape,
                    "duty" => entry.duty = shape,
                    _ => unreachable!(),
                }
            }
            "growth" => {
                if trimmed.is_empty() {
                    return;
                }
                let lower = trimmed.to_ascii_lowercase();
                let is_default = lower == "default";
                let exists = lower != "none"
                    && (is_default
                        || self
                            .raw
                            .index
                            .contains_key(&("growthshape".into(), lower.clone())));
                let load_name = self.raw.objects[index].name.clone();
                let entry = self.raw.load_sim.entry(index).or_default();
                if !exists {
                    if entry.invalid_reference.is_none() {
                        entry.invalid_reference = Some(ctx(format!(
                            "load `{load_name}`: growth references missing GrowthShape `{trimmed}` at assignment (native error 401)"
                        )));
                    }
                    return;
                }
                // `default` names the built-in GrowthShape (2.5 % a year
                // unless the script redefines it), not the circuit `%growth`.
                entry.growth = Some(lower);
            }
            "status" => {
                if trimmed.is_empty() {
                    return;
                }
                let entry = self.raw.load_sim.entry(index).or_default();
                let lower = trimmed.to_ascii_lowercase();
                if lower.starts_with('f') {
                    entry.status = RawLoadStatus::Fixed;
                } else if lower.starts_with('e') {
                    entry.status = RawLoadStatus::Exempt;
                } else if lower.starts_with('v') {
                    entry.status = RawLoadStatus::Variable;
                } else if entry.invalid_reference.is_none() {
                    let load_name = self.raw.objects[index].name.clone();
                    entry.invalid_reference = Some(ctx(format!(
                        "load `{load_name}`: unrecognized status `{trimmed}`"
                    )));
                }
            }
            "enabled" if !trimmed.is_empty() => {
                let enabled = matches!(trimmed.as_bytes()[0].to_ascii_lowercase(), b'y' | b't');
                self.raw.load_sim.entry(index).or_default().enabled = enabled;
            }
            _ => {}
        }
    }

    fn profile_bytes(
        &mut self,
        class: &str,
        name: &str,
        ctx: &dyn Fn(String) -> String,
    ) -> Result<Vec<u8>, String> {
        let path = self
            .resolve_or_warn(class, name, ctx)
            .ok_or("profile escapes acquisition root")?;
        if !self.charge_include(class, &path, ctx) {
            return Err("profile acquisition budget exhausted".into());
        }
        let bytes = self.loader.load_bytes(&path).map_err(|error| {
            self.warn_load_error(class, &path, &error, ctx);
            error.to_string()
        })?;
        self.include_bytes = self.include_bytes.saturating_add(bytes.len());
        if self.include_bytes > self.limits.max_include_bytes {
            return Err("profile byte budget exhausted".into());
        }
        Ok(bytes)
    }

    pub(super) fn finish_static_load(&mut self, index: usize) {
        if let Some(power) = self.raw.load_powers.get_mut(&index) {
            power.finish();
        }
        if let Some(shape) = self.raw.load_shapes.get_mut(&index) {
            shape.finish();
        }
    }

    pub(super) fn copy_static_load(&mut self, target: usize, source: usize) {
        if let Some(power) = self.raw.load_powers.get(&source).cloned() {
            self.raw
                .load_powers
                .entry(target)
                .or_default()
                .make_like(&power);
        }
        // `Load.MakeLike` copies the source's shapes, status, and growth even
        // when the source never set them, so a source without recorded
        // simulation properties resets the target to the defaults.
        let sim = self.raw.load_sim.get(&source).cloned().unwrap_or_default();
        self.raw.load_sim.entry(target).or_default().make_like(&sim);
        if let Some(shape) = self.raw.load_shapes.get(&source).cloned() {
            self.raw
                .load_shapes
                .entry(target)
                .or_default()
                .make_like(&shape);
        }
        if let Some(growth) = self.raw.growth_shapes.get(&source).cloned() {
            self.raw
                .growth_shapes
                .entry(target)
                .or_default()
                .make_like(&growth);
        }
    }
}

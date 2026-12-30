//! One static CSV inventory plus snapshot-major numeric frames for PyPSA.
//! Compare typed static fields before joining any values by row position.
use super::{BalancedNetwork, Diagnostics, GeneratorFindings, branch_limit};
use crate::format::{self, core_error, normalized_tap_warning};
use powerio_core::{Destination, Diagnostic, EmitResult, Error};
use std::{borrow::Cow, collections::BTreeMap};

pub type PypsaColumns = BTreeMap<(&'static str, &'static str), Vec<f64>>;

fn invalid(message: impl Into<String>) -> Error {
    core_error(crate::Error::Emit {
        format: super::FMT,
        message: message.into(),
    })
}

fn same<T: Copy + PartialEq>(a: T, b: T, field: &str) -> Result<(), Error> {
    if a != b {
        return Err(invalid(format!(
            "PyPSA cannot vary static attribute {field} across snapshots"
        )));
    }
    Ok(())
}

fn check_inventory(first: &BalancedNetwork, net: &BalancedNetwork) -> Result<(), Error> {
    same(first.base_mva(), net.base_mva(), "network.base_mva")?;
    for (name, a, b) in [
        ("buses", first.buses().len(), net.buses().len()),
        (
            "generators",
            first.generators().len(),
            net.generators().len(),
        ),
        ("loads", first.loads().len(), net.loads().len()),
        ("branches", first.branches().len(), net.branches().len()),
        ("storage_units", first.storage().len(), net.storage().len()),
        ("shunt_impedances", first.shunts().len(), net.shunts().len()),
    ] {
        if a != b {
            return Err(invalid(format!(
                "PyPSA temporal export requires a fixed component inventory: {name}"
            )));
        }
    }
    for (a, b) in first.buses().iter().zip(net.buses()) {
        same(
            (a.id, &a.uid, &a.name, a.kind, &a.location),
            (b.id, &b.uid, &b.name, b.kind, &b.location),
            "buses.identity",
        )?;
        same(
            (a.base_kv, a.vmin, a.vmax),
            (b.base_kv, b.vmin, b.vmax),
            "buses.voltage_limits",
        )?;
    }
    for (a, b) in first.generators().iter().zip(net.generators()) {
        same(
            (&a.uid, a.bus, a.in_service, a.vg),
            (&b.uid, b.bus, b.in_service, b.vg),
            "generators.bus/control",
        )?;
    }
    for (a, b) in first.loads().iter().zip(net.loads()) {
        same(
            (&a.uid, a.bus, a.in_service),
            (&b.uid, b.bus, b.in_service),
            "loads.bus/active",
        )?;
    }
    for (a, b) in first.branches().iter().zip(net.branches()) {
        same(
            (&a.uid, a.from, a.to, a.is_transformer(), a.in_service),
            (&b.uid, b.from, b.to, b.is_transformer(), b.in_service),
            "branches.identity/active",
        )?;
        same(
            (a.r, a.x, a.b, a.charging),
            (b.r, b.x, b.b, b.charging),
            "branches.impedance",
        )?;
        same(
            (a.calc_effective_tap(), a.angmin, a.angmax),
            (b.calc_effective_tap(), b.angmin, b.angmax),
            "branches.tap/angle_limits",
        )?;
    }
    for (a, b) in first.storage().iter().zip(net.storage()) {
        same(
            (
                &a.uid,
                a.bus,
                a.in_service,
                a.energy,
                a.energy_rating,
                a.charge_rating,
                a.discharge_rating,
            ),
            (
                &b.uid,
                b.bus,
                b.in_service,
                b.energy,
                b.energy_rating,
                b.charge_rating,
                b.discharge_rating,
            ),
            "storage_units.inventory",
        )?;
    }
    same(first.shunts(), net.shunts(), "shunt_impedances")?;
    Ok(())
}

struct Frames {
    // A scalar attribute stays one row until the first unequal snapshot.
    first: PypsaColumns,
    values: PypsaColumns,
    remaining: usize,
    count: usize,
    index: usize,
}

impl Frames {
    fn row(
        &mut self,
        table: &'static str,
        column: &'static str,
        values: impl Iterator<Item = f64> + Clone,
    ) -> Result<(), Error> {
        let key = (table, column);
        if let Some(frame) = self.values.get_mut(&key) {
            frame.extend(values);
            return Ok(());
        }
        let too_large = || invalid("PyPSA temporal arrays exceed the 64 MiB acquisition limit");
        if self.index == 0 {
            let mut row = Vec::new();
            for value in values {
                self.remaining = self
                    .remaining
                    .checked_sub(size_of::<f64>())
                    .ok_or_else(too_large)?;
                row.push(value);
            }
            // Solved voltages are results, even if every snapshot agrees.
            if matches!(column, "v_mag_pu" | "v_ang") && !row.is_empty() {
                self.expand(&mut row)?;
                self.values.insert(key, row);
            } else {
                self.first.insert(key, row);
            }
        } else if values.clone().ne(self.first[&key].iter().copied()) {
            if column == "p_nom" {
                return Err(invalid(
                    "PyPSA cannot vary static attribute generators.p_nom across snapshots",
                ));
            }
            let mut frame = self.first.remove(&key).expect("first row recorded");
            self.expand(&mut frame)?;
            let width = frame.len();
            for _ in 1..self.index {
                frame.extend_from_within(..width);
            }
            frame.extend(values);
            self.values.insert(key, frame);
        }
        Ok(())
    }

    fn expand(&mut self, row: &mut Vec<f64>) -> Result<(), Error> {
        let additional = row.len().saturating_mul(self.count - 1);
        self.remaining = self
            .remaining
            .checked_sub(additional.saturating_mul(size_of::<f64>()))
            .ok_or_else(|| invalid("PyPSA temporal arrays exceed the 64 MiB acquisition limit"))?;
        row.reserve_exact(additional);
        Ok(())
    }

    fn push(&mut self, net: &BalancedNetwork, warnings: &mut Diagnostics) -> Result<(), Error> {
        let set = super::bus_voltage_setpoints(net, warnings);
        self.row(
            "buses",
            "v_mag_pu_set",
            net.buses().iter().map(|b| set[&b.id]),
        )?;
        self.row("buses", "v_mag_pu", net.buses().iter().map(|b| b.vm))?;
        self.row(
            "buses",
            "v_ang",
            net.buses().iter().map(|b| b.va.to_radians()),
        )?;
        self.row("loads", "p_set", net.loads().iter().map(|l| l.p))?;
        self.row("loads", "q_set", net.loads().iter().map(|l| l.q))?;
        self.row(
            "storage_units",
            "p_set",
            net.storage().iter().map(|s| -s.ps),
        )?;
        self.row(
            "storage_units",
            "q_set",
            net.storage().iter().map(|s| -s.qs),
        )?;
        self.row(
            "storage_units",
            "efficiency_store",
            net.storage().iter().map(|s| s.charge_efficiency),
        )?;
        self.row(
            "storage_units",
            "efficiency_dispatch",
            net.storage().iter().map(|s| s.discharge_efficiency),
        )?;
        let generators = net.generators();
        self.row("generators", "p_set", generators.iter().map(|g| g.pg))?;
        self.row("generators", "q_set", generators.iter().map(|g| g.qg))?;
        let mut findings = GeneratorFindings::default();
        let dispatch: Vec<_> = generators.iter().map(|g| findings.columns(g)).collect();
        findings.report(net, warnings);
        for (i, column) in [
            "p_nom",
            "p_min_pu",
            "p_max_pu",
            "marginal_cost",
            "marginal_cost_quadratic",
        ]
        .into_iter()
        .enumerate()
        {
            self.row("generators", column, dispatch.iter().map(|g| g[i]))?;
        }
        let branches = net.branches();
        for (table, transformer) in [("lines", false), ("transformers", true)] {
            self.row(
                table,
                "s_max_pu",
                branches
                    .iter()
                    .filter(|b| b.is_transformer() == transformer)
                    .map(|b| b.rate_a),
            )?;
        }
        self.row(
            "transformers",
            "phase_shift",
            branches
                .iter()
                .filter(|b| b.is_transformer())
                .map(|b| b.shift),
        )?;
        Ok(())
    }

    // Only changing bounds need a new nominal value. A transformer's
    // impedance is written once on this base, never rescaled in pandas.
    #[allow(clippy::float_cmp)]
    fn finish(&mut self, net: &BalancedNetwork) -> Vec<Option<f64>> {
        let n = self.count;
        let mut bases = vec![None; net.branches().len()];
        for (table, transformer) in [("lines", false), ("transformers", true)] {
            let Some(frame) = self.values.get_mut(&(table, "s_max_pu")) else {
                continue;
            };
            let width = frame.len() / n;
            let branches = net
                .branches()
                .iter()
                .enumerate()
                .filter(|(_, b)| b.is_transformer() == transformer);
            for (col, (i, br)) in branches.enumerate() {
                let mut rates = frame[col..].iter().step_by(width).copied();
                if rates.clone().any(|v| v != br.rate_a) {
                    let nominal = rates
                        .clone()
                        .find(|v| v.is_finite() && *v > 0.0)
                        .unwrap_or(net.base_mva());
                    // A finite bound must not underflow to a zero bound or
                    // overflow to an unlimited one on the chosen base.
                    let safe = nominal.is_normal()
                        && rates.all(|v| {
                            let multiplier = v / nominal;
                            let product = multiplier * nominal;
                            !v.is_finite()
                                || v == 0.0
                                || (multiplier.is_normal() && product.is_finite() && product > 0.0)
                        });
                    bases[i] = Some(if safe { nominal } else { 1.0 });
                }
                for rate in frame[col..].iter_mut().step_by(width) {
                    *rate = branch_limit(*rate, transformer, net.base_mva(), bases[i]).1;
                }
            }
        }
        bases
    }
}

pub fn emit<'a>(
    mut points: impl ExactSizeIterator<Item = Result<Cow<'a, BalancedNetwork>, Error>>,
    max_bytes: usize,
) -> Result<(EmitResult, PypsaColumns), Error> {
    let mut frames = Frames {
        first: BTreeMap::new(),
        index: 0,
        values: BTreeMap::new(),
        remaining: max_bytes,
        count: points.len(),
    };
    let base = points
        .next()
        .ok_or_else(|| invalid("A PyPSA time series needs at least one snapshot"))??;
    let first = prepare(&base)?;
    frames.push(&first, &mut Diagnostics::new())?;
    let mut diagnostics = Vec::<Diagnostic>::new();
    for point in points {
        frames.index += 1;
        let network = point?;
        let net = prepare(&network)?;
        check_inventory(&first, &net)?;
        let mut warnings = Diagnostics::new();
        super::projection_warnings(&net, normalized_tap_warning(&network), &mut warnings);
        frames.push(&net, &mut warnings)?;
        diagnostics.extend(warnings.into_records());
        diagnostics.extend(format::sincal_source_omitted(&net));
    }
    let bases = frames.finish(&first);
    let result = format::emit_pypsa_tables(
        &first,
        normalized_tap_warning(&base),
        &bases,
        Vec::new(),
        &[],
        Destination::memory("case")?,
    )?;
    Ok((result.__with_diagnostics(diagnostics), frames.values))
}

fn prepare(net: &BalancedNetwork) -> Result<Cow<'_, BalancedNetwork>, Error> {
    net.check_thermal_limits().map_err(core_error)?;
    if net.ac_dc_equivalent().is_some() {
        return Err(core_error(crate::Error::UnsupportedAcDc));
    }
    net.physical_for_emission().map_err(core_error)
}

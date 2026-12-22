//! Branch-preserving load decomposition for canonical OpenDSS output.

use super::{Configuration, DistLoad, MulticonductorNetwork, delta_edges};
use std::collections::{BTreeMap, BTreeSet};

use crate::load_branch::parameters;

/// Reproduce the reader's kW/PF calculation. Allow only the roundoff
/// from scaling to per-phase watts and summing back to kW and kvar.
pub(super) fn factor_matches(kw: f64, kvar: f64, pf: f64) -> bool {
    let derived = kw
        * crate::electrical::calc_reactive_ratio(pf, crate::electrical::ReactiveRatioForm::OpenDss);
    derived.is_finite()
        && kvar.is_finite()
        && (derived - kvar).abs() <= 8.0 * f64::EPSILON * derived.abs().max(kvar.abs())
}

/// Whether the per phase values differ. Any nonzero imbalance needs
/// separate native single phase records.
#[allow(clippy::float_cmp)]
pub(super) fn nonuniform(xs: &[f64]) -> bool {
    xs.windows(2).any(|pair| pair[0] != pair[1])
}

pub(super) fn needs_split(load: &DistLoad) -> bool {
    nonuniform(&load.p_nom)
        || nonuniform(&load.q_nom)
        || parameters(&load.voltage_model)
            .iter()
            .any(|xs| nonuniform(xs))
}

pub(super) fn branch_maps(
    load: &DistLoad,
    return_index: Option<usize>,
) -> Option<Vec<Vec<String>>> {
    if load.q_nom.len() != load.p_nom.len() {
        return None;
    }
    phase_branch_maps(
        load.configuration,
        &load.terminal_map,
        load.p_nom.len(),
        return_index,
    )
}

/// The terminal list of each of `n` single phase branches. A delta element
/// gets its edges, any other element one hot terminal plus its return.
pub(super) fn phase_branch_maps(
    configuration: Configuration,
    map: &[String],
    n: usize,
    return_index: Option<usize>,
) -> Option<Vec<Vec<String>>> {
    if n == 0 {
        return None;
    }
    if configuration == Configuration::Delta {
        if !((n >= 3 && map.len() == n) || (n < 3 && map.len() == n + 1)) {
            return None;
        }
        return Some(
            delta_edges(map.len(), n)
                .into_iter()
                .map(|(a, b)| vec![map[a].clone(), map[b].clone()])
                .collect(),
        );
    }
    let return_index = return_index.or_else(|| (map.len() == n + 1).then_some(n));
    let hot: Vec<_> = (0..map.len())
        .filter(|i| Some(*i) != return_index)
        .collect();
    if hot.len() != n {
        return None;
    }
    Some(
        hot.into_iter()
            .map(|i| {
                let mut branch = vec![map[i].clone()];
                if let Some(r) = return_index {
                    branch.push(map[r].clone());
                }
                branch
            })
            .collect(),
    )
}

pub(super) fn validate(net: &MulticonductorNetwork) -> Result<(), String> {
    let mut names = BTreeSet::new();
    let grounded: BTreeMap<_, _> = net
        .buses()
        .iter()
        .map(|bus| (bus.id.to_ascii_lowercase(), bus.grounded.as_slice()))
        .collect();
    for load in net.loads() {
        if !names.insert(load.name.to_ascii_lowercase()) {
            return Err(format!("load {}: duplicate native object name", load.name));
        }
        super::storage::validate(load)?;
        crate::load_branch::validate_voltage_arrays(load)?;
        {
            let grounded = grounded
                .get(&load.bus.to_ascii_lowercase())
                .copied()
                .unwrap_or_default();
            let indices: Vec<_> = load
                .terminal_map
                .iter()
                .enumerate()
                .filter_map(|(i, t)| grounded.contains(t).then_some(i))
                .collect();
            let return_index = (indices.len() == 1).then(|| indices[0]);
            let misordered = load.configuration != Configuration::Delta
                && return_index.is_some_and(|i| i + 1 != load.terminal_map.len());
            if (needs_split(load) || misordered) && branch_maps(load, return_index).is_none() {
                return Err(format!(
                    "load {}: branch powers do not align with its terminal map",
                    load.name
                ));
            }
        }
    }
    Ok(())
}

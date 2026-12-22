//! Stable electrical load-branch identities and terminal incidence for
//! multiconductor loads.

use std::collections::BTreeSet;
use std::fmt;

use powerio_core::Error;
use serde::{Deserialize, Deserializer, Serialize};

use crate::connection::{calc_connection_channels, calc_mapped_neutral_position};
use crate::diagnostics::codes as C;
use crate::model::{Configuration, DistLoad, DistLoadVoltageModel, MulticonductorNetwork};

pub(crate) fn parameters(model: &DistLoadVoltageModel) -> Vec<&[f64]> {
    match model {
        DistLoadVoltageModel::ConstantPower { v_nom }
        | DistLoadVoltageModel::ConstantCurrent { v_nom }
        | DistLoadVoltageModel::ConstantImpedance { v_nom }
        | DistLoadVoltageModel::BoundedConstantPower { v_nom, .. } => vec![v_nom],
        DistLoadVoltageModel::Exponential {
            v_nom,
            gamma_p,
            gamma_q,
        }
        | DistLoadVoltageModel::BoundedExponential {
            v_nom,
            gamma_p,
            gamma_q,
            ..
        } => vec![v_nom, gamma_p, gamma_q],
        DistLoadVoltageModel::Zip {
            v_nom,
            alpha_z,
            alpha_i,
            alpha_p,
            beta_z,
            beta_i,
            beta_p,
        }
        | DistLoadVoltageModel::BoundedZip {
            v_nom,
            alpha_z,
            alpha_i,
            alpha_p,
            beta_z,
            beta_i,
            beta_p,
            ..
        } => vec![v_nom, alpha_z, alpha_i, alpha_p, beta_z, beta_i, beta_p],
    }
}

pub(crate) fn phase_model(model: &DistLoadVoltageModel, phase: usize) -> DistLoadVoltageModel {
    let mut model = model.clone();
    let arrays = match &mut model {
        DistLoadVoltageModel::ConstantPower { v_nom }
        | DistLoadVoltageModel::ConstantCurrent { v_nom }
        | DistLoadVoltageModel::ConstantImpedance { v_nom }
        | DistLoadVoltageModel::BoundedConstantPower { v_nom, .. } => vec![v_nom],
        DistLoadVoltageModel::Exponential {
            v_nom,
            gamma_p,
            gamma_q,
        }
        | DistLoadVoltageModel::BoundedExponential {
            v_nom,
            gamma_p,
            gamma_q,
            ..
        } => vec![v_nom, gamma_p, gamma_q],
        DistLoadVoltageModel::Zip {
            v_nom,
            alpha_z,
            alpha_i,
            alpha_p,
            beta_z,
            beta_i,
            beta_p,
        }
        | DistLoadVoltageModel::BoundedZip {
            v_nom,
            alpha_z,
            alpha_i,
            alpha_p,
            beta_z,
            beta_i,
            beta_p,
            ..
        } => vec![v_nom, alpha_z, alpha_i, alpha_p, beta_z, beta_i, beta_p],
    };
    for (i, values) in arrays.into_iter().enumerate() {
        // Empty nominal voltages are a supported legacy convention. Public
        // emission validates every supplied array before selecting a branch.
        if i != 0 || values.len() != 1 {
            *values = values.get(phase).copied().into_iter().collect();
        }
    }
    model
}

pub(crate) fn validate_voltage_arrays(load: &DistLoad) -> Result<(), String> {
    let n = load.p_nom.len();
    for (i, array) in parameters(&load.voltage_model).iter().enumerate() {
        let legacy_scalar_voltage = i == 0
            && array.len() == 1
            && !matches!(
                load.voltage_model,
                DistLoadVoltageModel::BoundedZip { .. }
                    | DistLoadVoltageModel::BoundedExponential { .. }
                    | DistLoadVoltageModel::BoundedConstantPower { .. }
            );
        if (i != 0 || !array.is_empty()) && array.len() != n && !legacy_scalar_voltage {
            return Err(format!(
                "load {}: voltage-law array must align with its {n} power branches",
                load.name
            ));
        }
    }
    Ok(())
}

const MAX_LOAD_NAME_BYTES: usize = 65_536;

fn valid_part(value: &str) -> bool {
    !value.is_empty() && value.len() <= MAX_LOAD_NAME_BYTES && !value.contains('\0')
}

/// Stable electrical identity of one power-consuming branch within a [`DistLoad`].
///
/// Unlike conductor-addressed terminal tables, a [`LoadBranchId`] names an
/// electrical branch `(from_terminal -> to_terminal)` (with `to_terminal == None`
/// when returning through implicit ground). Explicit return or neutral
/// conductors never receive a separate [`LoadBranchId`].
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LoadBranchId {
    load: Box<str>,
    branch_index: u32,
    from_terminal: Box<str>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    to_terminal: Option<Box<str>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLoadBranchId {
    load: String,
    branch_index: u32,
    from_terminal: String,
    #[serde(default)]
    to_terminal: Option<String>,
}

impl<'de> Deserialize<'de> for LoadBranchId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawLoadBranchId::deserialize(deserializer)?;
        Self::new(
            raw.load,
            raw.branch_index as usize,
            raw.from_terminal,
            raw.to_terminal,
        )
        .map_err(serde::de::Error::custom)
    }
}

impl LoadBranchId {
    /// Construct a validated load-branch identity.
    ///
    /// # Errors
    /// Returns `VALIDATE.DIST.LOAD_BRANCH_INVALID` if any name is empty,
    /// contains NUL, exceeds the identifier bound, `branch_index` exceeds
    /// [`u32::MAX`], or `from_terminal == to_terminal`.
    pub fn new(
        load: impl Into<String>,
        branch_index: usize,
        from_terminal: impl Into<String>,
        to_terminal: Option<String>,
    ) -> Result<Self, Error> {
        let load = load.into();
        let from_terminal = from_terminal.into();
        let branch_u32 = u32::try_from(branch_index).map_err(|_| {
            Error::new(
                &C::VALIDATE_DIST_LOAD_BRANCH_INVALID,
                format!("load `{load}` branch index {branch_index} exceeds u32::MAX"),
            )
        })?;
        if !valid_part(&load) || !valid_part(&from_terminal) {
            return Err(Error::new(
                &C::VALIDATE_DIST_LOAD_BRANCH_INVALID,
                "load branch identity requires nonempty bounded load and terminal names",
            ));
        }
        if let Some(ref to) = to_terminal {
            if !valid_part(to) {
                return Err(Error::new(
                    &C::VALIDATE_DIST_LOAD_BRANCH_INVALID,
                    format!("load `{load}` branch return terminal must be nonempty and bounded"),
                ));
            }
            if to == &from_terminal {
                return Err(Error::new(
                    &C::VALIDATE_DIST_LOAD_BRANCH_INVALID,
                    format!(
                        "load `{load}` branch {branch_index} short-circuits terminal `{from_terminal}` to itself"
                    ),
                ));
            }
        }
        Ok(Self {
            load: load.into_boxed_str(),
            branch_index: branch_u32,
            from_terminal: from_terminal.into_boxed_str(),
            to_terminal: to_terminal.map(String::into_boxed_str),
        })
    }

    /// Name of the owning [`DistLoad`].
    #[must_use]
    pub fn load(&self) -> &str {
        &self.load
    }

    /// Zero-based branch position within `DistLoad::p_nom` / `DistLoad::q_nom`.
    #[must_use]
    pub const fn branch_index(&self) -> usize {
        self.branch_index as usize
    }

    /// Positive terminal name on the load's bus.
    #[must_use]
    pub fn from_terminal(&self) -> &str {
        &self.from_terminal
    }

    /// Return terminal name on the load's bus, or `None` when returning through
    /// implicit ground.
    #[must_use]
    pub fn to_terminal(&self) -> Option<&str> {
        self.to_terminal.as_deref()
    }
}

impl fmt::Display for LoadBranchId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.to_terminal {
            Some(to) => write!(
                formatter,
                "{}[{}]:{}->{}",
                self.load, self.branch_index, self.from_terminal, to
            ),
            None => write!(
                formatter,
                "{}[{}]:{}->0",
                self.load, self.branch_index, self.from_terminal
            ),
        }
    }
}

/// Resolved terminal incidence for one electrical branch of a [`DistLoad`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct LoadBranch {
    /// Stable electrical identity of this branch.
    pub id: LoadBranchId,
    /// Bus ID hosting the load.
    pub bus: String,
    /// Position of [`LoadBranchId::from_terminal`] in `DistLoad::terminal_map`.
    pub from_position: usize,
    /// Position of [`LoadBranchId::to_terminal`] in `DistLoad::terminal_map`,
    /// or `None` when returning through implicit ground.
    pub to_position: Option<usize>,
    /// Whether the return terminal is grounded (`None`, `"0"`, or listed in
    /// `DistBus::grounded`).
    pub return_is_grounded: bool,
}

impl LoadBranch {
    /// Construct a resolved [`LoadBranch`].
    #[must_use]
    pub fn new(
        id: LoadBranchId,
        bus: impl Into<String>,
        from_position: usize,
        to_position: Option<usize>,
        return_is_grounded: bool,
    ) -> Self {
        Self {
            id,
            bus: bus.into(),
            from_position,
            to_position,
            return_is_grounded,
        }
    }
}

/// Resolve the canonical electrical branches of one [`DistLoad`] against `network`.
///
/// Supported connections:
/// - `SinglePhase` with `1` power and `1` terminal (to ground) or `2` terminals
///   (`terminal[0] -> terminal[1]`, covering both line-to-neutral and
///   phase-to-phase single-phase loads);
/// - `Wye` with `k` powers and `k` phase terminals (implicit ground return);
/// - `Wye` with `k` powers and `k + 1` terminals (explicit neutral/return
///   terminal identified via [`calc_mapped_neutral_position`]; the neutral
///   terminal receives no branch);
/// - `Delta` with `(2, 1)`, `(3, 2)` OpenDSS two-phase open-delta
///   (`0 -> 1`, `1 -> 2`), `(k, k)` closed delta ring, or `(2k, k)` terminal pairs.
///
/// # Errors
/// Returns `VALIDATE.DIST.LOAD_BRANCH_INVALID` if `p_nom` and `q_nom` have
/// mismatched or zero length, the load's bus or terminals are undeclared,
/// `terminal_map` repeats a terminal, or the connection/arity combination is
/// ambiguous or unsupported.
#[allow(clippy::too_many_lines)]
pub fn resolve_load_branches(
    network: &MulticonductorNetwork,
    load: &DistLoad,
) -> Result<Vec<LoadBranch>, Error> {
    if load.p_nom.len() != load.q_nom.len() {
        return Err(Error::new(
            &C::VALIDATE_DIST_LOAD_BRANCH_INVALID,
            format!(
                "load `{}` has {} active powers and {} reactive powers",
                load.name,
                load.p_nom.len(),
                load.q_nom.len()
            ),
        ));
    }
    let branch_count = load.p_nom.len();
    if branch_count == 0 {
        return Err(Error::new(
            &C::VALIDATE_DIST_LOAD_BRANCH_INVALID,
            format!("load `{}` declares zero branches", load.name),
        ));
    }
    if load.terminal_map.is_empty() {
        return Err(Error::new(
            &C::VALIDATE_DIST_LOAD_BRANCH_INVALID,
            format!("load `{}` has an empty terminal_map", load.name),
        ));
    }
    let bus = network.bus(&load.bus).ok_or_else(|| {
        Error::new(
            &C::VALIDATE_DIST_LOAD_BRANCH_INVALID,
            format!(
                "load `{}` references undeclared bus `{}`",
                load.name, load.bus
            ),
        )
    })?;

    let mut seen_terminals = BTreeSet::new();
    for terminal in &load.terminal_map {
        if terminal != "0" && !bus.terminals.iter().any(|t| t == terminal) {
            return Err(Error::new(
                &C::VALIDATE_DIST_LOAD_BRANCH_INVALID,
                format!(
                    "load `{}` maps terminal `{terminal}` not declared on bus `{}`",
                    load.name, bus.id
                ),
            ));
        }
        if !seen_terminals.insert(terminal.as_str()) {
            return Err(Error::new(
                &C::VALIDATE_DIST_LOAD_BRANCH_INVALID,
                format!(
                    "load `{}` repeats terminal `{terminal}` in terminal_map",
                    load.name
                ),
            ));
        }
    }

    if load.configuration == Configuration::SinglePhase && branch_count != 1 {
        return Err(Error::new(
            &C::VALIDATE_DIST_LOAD_BRANCH_INVALID,
            format!(
                "single-phase load `{}` declares {branch_count} branch powers; expected 1",
                load.name
            ),
        ));
    }

    let declared_refs: Vec<&str> = bus.terminals.iter().map(String::as_str).collect();
    let channels = {
        let neutral = if load.configuration == Configuration::Wye {
            let found = calc_mapped_neutral_position(
                &declared_refs,
                &load.terminal_map,
                network.terminal_conventions(),
            )
            .map_err(|reason| {
                Error::new(
                    &C::VALIDATE_DIST_LOAD_BRANCH_INVALID,
                    format!("load `{}` on bus `{}`: {reason}", load.name, bus.id),
                )
            })?;
            if load.terminal_map.len() == branch_count && found.is_some() {
                return Err(Error::new(
                    &C::VALIDATE_DIST_LOAD_BRANCH_INVALID,
                    format!(
                        "load `{}` on bus `{}` maps a neutral/earth terminal as a power-consuming wye phase",
                        load.name, bus.id
                    ),
                ));
            }
            found
        } else {
            None
        };
        calc_connection_channels(
            load.configuration,
            load.terminal_map.len(),
            branch_count,
            neutral,
        )
        .map_err(|reason| {
            Error::new(
                &C::VALIDATE_DIST_LOAD_BRANCH_INVALID,
                format!("load `{}`: {reason}", load.name),
            )
        })?
        .into_iter()
        .map(|ch| (ch.from, ch.to))
        .collect::<Vec<_>>()
    };

    let mut out = Vec::with_capacity(channels.len());
    for (idx, (from_pos, to_pos)) in channels.into_iter().enumerate() {
        let from_terminal = load.terminal_map[from_pos].clone();
        let to_terminal = to_pos.map(|pos| load.terminal_map[pos].clone());
        let return_is_grounded = match &to_terminal {
            None => true,
            Some(t) => t == "0" || bus.grounded.iter().any(|g| g == t),
        };
        let id = LoadBranchId::new(&load.name, idx, from_terminal, to_terminal)?;
        out.push(LoadBranch::new(
            id,
            bus.id.clone(),
            from_pos,
            to_pos,
            return_is_grounded,
        ));
    }
    Ok(out)
}

/// Resolve canonical electrical branches across every [`DistLoad`] in `network`
/// in `network.loads()` order, rejecting duplicate load names or branch IDs.
///
/// # Errors
/// Returns `VALIDATE.DIST.LOAD_BRANCH_INVALID` if any load fails
/// [`resolve_load_branches`] or if two loads share an identifier under the
/// network's identifier-folding rule.
pub fn resolve_network_load_branches(
    network: &MulticonductorNetwork,
) -> Result<Vec<LoadBranch>, Error> {
    let mut seen_loads = BTreeSet::new();
    let mut seen_ids = BTreeSet::new();
    let mut all = Vec::new();
    for load in network.loads() {
        let load_key = network.identifier_key(&load.name);
        if !seen_loads.insert(load_key) {
            return Err(Error::new(
                &C::VALIDATE_DIST_LOAD_BRANCH_INVALID,
                format!("network declares duplicate load `{}`", load.name),
            ));
        }
        for branch in resolve_load_branches(network, load)? {
            if !seen_ids.insert(branch.id.clone()) {
                return Err(Error::new(
                    &C::VALIDATE_DIST_LOAD_BRANCH_INVALID,
                    format!("duplicate load branch identity `{}`", branch.id),
                ));
            }
            all.push(branch);
        }
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DistBus, DistLoadVoltageModel};

    fn base_network() -> MulticonductorNetwork {
        let mut net = MulticonductorNetwork::default();
        let mut bus = DistBus::new("b1", vec!["1".into(), "2".into(), "3".into(), "4".into()]);
        bus.grounded = vec!["4".into()];
        let mut bus_ungrounded =
            DistBus::new("b2", vec!["1".into(), "2".into(), "3".into(), "4".into()]);
        bus_ungrounded.grounded.clear();
        net.buses_mut().push(bus);
        net.buses_mut().push(bus_ungrounded);
        net
    }

    fn make_load(
        name: &str,
        bus: &str,
        terminals: &[&str],
        configuration: Configuration,
        branches: usize,
    ) -> DistLoad {
        DistLoad {
            name: name.into(),
            bus: bus.into(),
            terminal_map: terminals.iter().map(|s| (*s).to_owned()).collect(),
            configuration,
            p_nom: vec![1000.0; branches],
            q_nom: vec![500.0; branches],
            voltage_model: DistLoadVoltageModel::ConstantPower {
                v_nom: vec![240.0; branches],
            },
            extras: crate::model::Extras::new(),
        }
    }

    #[test]
    fn canonical_identities_cover_ln_ll_explicit_neutral_wye_and_delta() {
        let mut net = base_network();
        net.loads_mut().push(make_load(
            "ln",
            "b1",
            &["1", "4"],
            Configuration::SinglePhase,
            1,
        ));
        net.loads_mut().push(make_load(
            "ll",
            "b1",
            &["1", "2"],
            Configuration::SinglePhase,
            1,
        ));
        net.loads_mut().push(make_load(
            "wye_n",
            "b2",
            &["1", "2", "3", "4"],
            Configuration::Wye,
            3,
        ));
        net.loads_mut().push(make_load(
            "delta3",
            "b1",
            &["1", "2", "3"],
            Configuration::Delta,
            3,
        ));
        net.loads_mut().push(make_load(
            "delta2",
            "b1",
            &["1", "2", "3"],
            Configuration::Delta,
            2,
        ));

        let branches = resolve_network_load_branches(&net).unwrap();
        assert_eq!(branches.len(), 1 + 1 + 3 + 3 + 2);

        // 1-phase LN on grounded neutral 4
        assert_eq!(branches[0].id.from_terminal(), "1");
        assert_eq!(branches[0].id.to_terminal(), Some("4"));
        assert!(branches[0].return_is_grounded);

        // 1-phase phase-to-phase (1 -> 2)
        assert_eq!(branches[1].id.from_terminal(), "1");
        assert_eq!(branches[1].id.to_terminal(), Some("2"));
        assert!(!branches[1].return_is_grounded);

        // 3-phase explicit-neutral ungrounded wye: 3 branches to neutral "4", no 4th neutral branch!
        let wye_branches = &branches[2..5];
        assert_eq!(
            wye_branches
                .iter()
                .map(|b| (
                    b.id.from_terminal(),
                    b.id.to_terminal(),
                    b.return_is_grounded
                ))
                .collect::<Vec<_>>(),
            vec![
                ("1", Some("4"), false),
                ("2", Some("4"), false),
                ("3", Some("4"), false),
            ]
        );

        // 3-phase closed delta ring: 1->2, 2->3, 3->1
        let d3 = &branches[5..8];
        assert_eq!(
            d3.iter()
                .map(|b| (b.id.from_terminal(), b.id.to_terminal()))
                .collect::<Vec<_>>(),
            vec![("1", Some("2")), ("2", Some("3")), ("3", Some("1"))]
        );

        // 2-phase open delta: 1->2, 2->3
        let d2 = &branches[8..10];
        assert_eq!(
            d2.iter()
                .map(|b| (b.id.from_terminal(), b.id.to_terminal()))
                .collect::<Vec<_>>(),
            vec![("1", Some("2")), ("2", Some("3"))]
        );

        // JSON roundtrip preserves exact identity
        let json = serde_json::to_string(&branches).unwrap();
        let back: Vec<LoadBranch> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, branches);
    }

    #[test]
    fn duplicate_mismatched_and_ambiguous_loads_fail_precisely() {
        let mut net = base_network();
        let bad_single = make_load("bad_sp", "b1", &["1", "2"], Configuration::SinglePhase, 2);
        assert!(resolve_load_branches(&net, &bad_single).is_err());

        let neutral_as_phase = make_load(
            "neutral_phase",
            "b1",
            &["1", "2", "3", "4"],
            Configuration::Wye,
            4,
        );
        assert!(resolve_load_branches(&net, &neutral_as_phase).is_err());

        net.loads_mut().push(make_load(
            "dup",
            "b1",
            &["1", "4"],
            Configuration::SinglePhase,
            1,
        ));
        net.loads_mut().push(make_load(
            "dup",
            "b1",
            &["2", "4"],
            Configuration::SinglePhase,
            1,
        ));
        assert!(resolve_network_load_branches(&net).is_err());
    }
}

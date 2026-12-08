//! Test-only electrical normalization of ideal-source series equivalents.
//! No generated names or retained extras are trusted: cancellation requires
//! two one-conductor, shunt-free branches, exclusive internal nodes, and
//! exactly opposite complex series impedances.

use std::collections::{BTreeMap, BTreeSet};

use super::electrical_projection::generated_source_identity;

use num_complex::Complex64;
use powerio_dist::{DistLine, MulticonductorNetwork};

type Node = (String, String);

fn node(bus: &str, terminal: &str) -> Node {
    (bus.to_ascii_lowercase(), terminal.to_owned())
}

fn uses(net: &MulticonductorNetwork) -> BTreeMap<Node, usize> {
    let mut uses = BTreeMap::new();
    let mut add = |bus: &str, terminals: &[String]| {
        for terminal in terminals {
            *uses.entry(node(bus, terminal)).or_default() += 1;
        }
    };
    for line in net.lines() {
        add(&line.bus_from, &line.terminal_map_from);
        add(&line.bus_to, &line.terminal_map_to);
    }
    for switch in net.switches() {
        add(&switch.bus_from, &switch.terminal_map_from);
        add(&switch.bus_to, &switch.terminal_map_to);
    }
    for load in net.loads() {
        add(&load.bus, &load.terminal_map);
    }
    for generator in net.generators() {
        add(&generator.bus, &generator.terminal_map);
    }
    for shunt in net.shunts() {
        add(&shunt.bus, &shunt.terminal_map);
    }
    for capacitor in net.capacitors() {
        add(&capacitor.bus, &capacitor.terminal_map);
    }
    for ibr in net.ibrs() {
        add(&ibr.bus, &ibr.terminal_map);
    }
    for transformer in net.transformers() {
        for winding in &transformer.windings {
            add(&winding.bus, &winding.terminal_map);
        }
    }
    for source in net.sources() {
        add(&source.bus, &source.terminal_map);
        if let Some(reference) = &source.reference_terminal {
            add(&source.bus, std::slice::from_ref(reference));
        }
    }
    uses
}

fn series(net: &MulticonductorNetwork, line: &DistLine) -> Option<Complex64> {
    let code = net.linecode(&line.linecode)?;
    if code.n_conductors != 1
        || line.terminal_map_from.len() != 1
        || line.terminal_map_to.len() != 1
        || [&code.g_from, &code.g_to, &code.b_from, &code.b_to]
            .iter()
            .any(|m| m.iter().flatten().any(|&v| v != 0.0))
    {
        return None;
    }
    let z = Complex64::new(code.r_series[0][0], code.x_series[0][0]) * line.length;
    (z.re.is_finite() && z.im.is_finite() && z != Complex64::default()).then_some(z)
}

fn grounded(net: &MulticonductorNetwork, port: &Node) -> bool {
    net.bus(&port.0).unwrap().grounded.contains(&port.1)
}

fn has_voltage_constraints(bus: &powerio_dist::DistBus) -> bool {
    [
        bus.v_min.is_some(),
        bus.v_max.is_some(),
        bus.v_min_phase.is_some(),
        bus.v_max_phase.is_some(),
        bus.vpn_min.is_some(),
        bus.vpn_max.is_some(),
        bus.vpp_min.is_some(),
        bus.vpp_max.is_some(),
        bus.vpos_min.is_some(),
        bus.vpos_max.is_some(),
        bus.vneg_max.is_some(),
        bus.vzero_max.is_some(),
        bus.vn_max.is_some(),
    ]
    .iter()
    .any(|present| *present)
        || ["pmd_vm_pair_lb", "pmd_vm_pair_ub"]
            .iter()
            .any(|key| bus.extras.contains_key(*key))
}

/// Recover the exact ideal contact encoded by two opposite series primitives.
/// The internal nodes must be exclusive, ungrounded, shunt-free and unlocated.
fn contract_switch_pairs(network: &MulticonductorNetwork) -> MulticonductorNetwork {
    let mut net = network.clone();
    loop {
        let usage = uses(&net);
        let candidate = net.lines().iter().enumerate().find_map(|(i, a)| {
            let middle = net.bus(&a.bus_to)?;
            let n = a.terminal_map_to.len();
            if a.extras.get("dss_switch") != Some(&serde_json::Value::Bool(true))
                || n == 0
                || a.terminal_map_from.len() != n
                || middle.location.is_some()
                || has_voltage_constraints(middle)
                || !middle.grounded.is_empty()
                || middle.terminals != a.terminal_map_to
                || a.terminal_map_to
                    .iter()
                    .any(|t| usage.get(&node(&a.bus_to, t)) != Some(&2))
            {
                return None;
            }
            let ca = net.linecode(&a.linecode)?;
            net.lines().iter().enumerate().find_map(|(j, b)| {
                if i == j
                    || !b.bus_from.eq_ignore_ascii_case(&a.bus_to)
                    || b.terminal_map_from != a.terminal_map_to
                    || b.terminal_map_to.len() != n
                    || a.bus_from.eq_ignore_ascii_case(&b.bus_to)
                {
                    return None;
                }
                let cb = net.linecode(&b.linecode)?;
                if ca.n_conductors != n
                    || cb.n_conductors != n
                    || [
                        &ca.g_from, &ca.g_to, &ca.b_from, &ca.b_to, &cb.g_from, &cb.g_to,
                        &cb.b_from, &cb.b_to,
                    ]
                    .iter()
                    .any(|m| m.iter().flatten().any(|v| *v != 0.0))
                {
                    return None;
                }
                for (ma, mb) in [(&ca.r_series, &cb.r_series), (&ca.x_series, &cb.x_series)] {
                    for row in 0..n {
                        for col in 0..n {
                            let (x, y) = (ma[row][col] * a.length, mb[row][col] * b.length);
                            if !x.is_finite() || !y.is_finite() || x + y != 0.0 {
                                return None;
                            }
                        }
                    }
                }
                if ca.r_series.iter().flatten().all(|v| *v == 0.0)
                    && ca.x_series.iter().flatten().all(|v| *v == 0.0)
                {
                    return None;
                }
                Some((i, j, a.clone(), b.clone()))
            })
        });
        let Some((i, j, a, b)) = candidate else {
            break;
        };
        net.lines_mut().remove(i.max(j));
        net.lines_mut().remove(i.min(j));
        net.switches_mut().push(powerio_dist::DistSwitch::new(
            a.name,
            a.bus_from,
            b.bus_to,
            a.terminal_map_from,
            b.terminal_map_to,
            false,
        ));
        net.buses_mut()
            .retain(|bus| !bus.id.eq_ignore_ascii_case(&a.bus_to));
    }
    net
}

/// Eliminate an unrated ideal phase switch to a private grounded return.
/// No generated name is trusted: every unmapped terminal must be ground,
/// no voltage bounds or location may be lost, and no impedance extras apply.
#[allow(clippy::too_many_lines)] // one electrical proof and exhaustive owner rewrite
fn contract_ground_returns(network: &MulticonductorNetwork) -> MulticonductorNetwork {
    let mut net = network.clone();
    loop {
        let candidate = net.switches().iter().enumerate().find_map(|(index, s)| {
            if s.open
                || s.i_max.is_some()
                || s.bus_from.eq_ignore_ascii_case(&s.bus_to)
                || s.extras.iter().any(|(key, value)| match key.as_str() {
                    "ravens_mrid" => false,
                    "pmd_length" => !value.as_f64().is_some_and(|v| v.is_finite() && v > 0.0),
                    "pmd_rs" | "pmd_xs" | "pmd_g_fr" | "pmd_g_to" | "pmd_b_fr" | "pmd_b_to" => {
                        !value.as_array().is_some_and(|rows| {
                            rows.iter().all(|r| {
                                r.as_array()
                                    .is_some_and(|row| row.iter().all(|v| v.as_f64() == Some(0.0)))
                            })
                        })
                    }
                    _ => true,
                })
            {
                return None;
            }
            let bus = net.bus(&s.bus_from)?;
            if bus.location.is_some()
                || has_voltage_constraints(bus)
                || bus
                    .extras
                    .keys()
                    .any(|key| !matches!(key.as_str(), "ravens_mrid" | "pmd_vbase"))
                || net.lines().iter().any(|l| {
                    l.bus_from.eq_ignore_ascii_case(&bus.id)
                        || l.bus_to.eq_ignore_ascii_case(&bus.id)
                })
                || net.switches().iter().enumerate().any(|(i, other)| {
                    i != index
                        && (other.bus_from.eq_ignore_ascii_case(&bus.id)
                            || other.bus_to.eq_ignore_ascii_case(&bus.id))
                })
            {
                return None;
            }
            if !bus
                .grounded
                .iter()
                .any(|t| !s.terminal_map_from.contains(t))
                || !bus
                    .terminals
                    .iter()
                    .all(|t| s.terminal_map_from.contains(t) || bus.grounded.contains(t))
                || s.terminal_map_from.len() != s.terminal_map_to.len()
            {
                return None;
            }
            Some((index, s.clone(), bus.grounded.clone()))
        });
        let Some((index, s, grounded)) = candidate else {
            break;
        };
        let rewrite = |bus: &mut String, map: &mut Vec<String>| {
            if !bus.eq_ignore_ascii_case(&s.bus_from) {
                return;
            }
            bus.clone_from(&s.bus_to);
            for terminal in map {
                if let Some(i) = s.terminal_map_from.iter().position(|t| t == terminal) {
                    terminal.clone_from(&s.terminal_map_to[i]);
                } else if grounded.contains(terminal) {
                    *terminal = "0".into();
                }
            }
        };
        let target = net
            .buses_mut()
            .iter_mut()
            .find(|b| b.id.eq_ignore_ascii_case(&s.bus_to))
            .unwrap();
        if !target.terminals.contains(&"0".to_string()) {
            target.terminals.push("0".into());
        }
        target.grounded.push("0".into());
        for t in &grounded {
            if let Some(i) = s.terminal_map_from.iter().position(|v| v == t)
                && !target.grounded.contains(&s.terminal_map_to[i])
            {
                target.grounded.push(s.terminal_map_to[i].clone());
            }
        }
        net.switches_mut().remove(index);
        for line in net.lines_mut() {
            rewrite(&mut line.bus_from, &mut line.terminal_map_from);
            rewrite(&mut line.bus_to, &mut line.terminal_map_to);
        }
        for switch in net.switches_mut() {
            rewrite(&mut switch.bus_from, &mut switch.terminal_map_from);
            rewrite(&mut switch.bus_to, &mut switch.terminal_map_to);
        }
        for l in net.loads_mut() {
            rewrite(&mut l.bus, &mut l.terminal_map);
        }
        for g in net.generators_mut() {
            rewrite(&mut g.bus, &mut g.terminal_map);
        }
        for sh in net.shunts_mut() {
            rewrite(&mut sh.bus, &mut sh.terminal_map);
        }
        for c in net.capacitors_mut() {
            rewrite(&mut c.bus, &mut c.terminal_map);
        }
        for i in net.ibrs_mut() {
            rewrite(&mut i.bus, &mut i.terminal_map);
        }
        for v in net.sources_mut() {
            let was = v.bus.eq_ignore_ascii_case(&s.bus_from);
            rewrite(&mut v.bus, &mut v.terminal_map);
            if was && let Some(t) = v.reference_terminal.as_mut() {
                if let Some(i) = s.terminal_map_from.iter().position(|x| x == t) {
                    t.clone_from(&s.terminal_map_to[i]);
                } else if grounded.contains(t) {
                    *t = "0".into();
                }
            }
        }
        for t in net.transformers_mut() {
            for w in &mut t.windings {
                rewrite(&mut w.bus, &mut w.terminal_map);
            }
        }
        net.buses_mut()
            .retain(|b| !b.id.eq_ignore_ascii_case(&s.bus_from));
    }
    net
}

/// Eliminate only series pairs whose KCL and KVL prove an ideal constraint
/// at the far terminal. An additional device connection prevents elimination.
pub fn contract_source_pairs(network: &MulticonductorNetwork) -> MulticonductorNetwork {
    let mut net = contract_ground_returns(&contract_switch_pairs(network));
    loop {
        let before = net.lines().len();
        for index in 0..net.sources().len() {
            let source = &net.sources()[index];
            if source.terminal_map.len() != 1 {
                continue;
            }
            let start = node(&source.bus, &source.terminal_map[0]);
            let uses = uses(&net);
            if uses.get(&start) != Some(&2) || grounded(&net, &start) {
                continue;
            }
            let Some((first_idx, first)) = net.lines().iter().enumerate().find(|(_, l)| {
                l.terminal_map_from.len() == 1
                    && node(&l.bus_from, &l.terminal_map_from[0]) == start
            }) else {
                continue;
            };
            let Some(z1) = series(&net, first) else {
                continue;
            };
            let middle = node(&first.bus_to, &first.terminal_map_to[0]);
            if middle == start || uses.get(&middle) != Some(&2) || grounded(&net, &middle) {
                continue;
            }
            let Some((second_idx, second)) = net.lines().iter().enumerate().find(|(i, l)| {
                *i != first_idx
                    && l.terminal_map_from.len() == 1
                    && node(&l.bus_from, &l.terminal_map_from[0]) == middle
            }) else {
                continue;
            };
            if series(&net, second) != Some(-z1) {
                continue;
            }
            let end = node(&second.bus_to, &second.terminal_map_to[0]);
            if end == start
                || end == middle
                || source.reference_terminal.is_some() && !source.bus.eq_ignore_ascii_case(&end.0)
            {
                continue;
            }
            let removed_codes = [first.linecode.clone(), second.linecode.clone()];
            let source = &mut net.sources_mut()[index];
            source.bus.clone_from(&end.0);
            source.terminal_map = vec![end.1];
            net.lines_mut().remove(first_idx.max(second_idx));
            net.lines_mut().remove(first_idx.min(second_idx));
            let used_codes: BTreeSet<_> = net
                .lines()
                .iter()
                .map(|l| l.linecode.to_ascii_lowercase())
                .collect();
            net.line_codes_mut().retain(|c| {
                !removed_codes
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&c.name))
                    || used_codes.contains(&c.name.to_ascii_lowercase())
            });
            let remaining = self::uses(&net);
            let internal_buses = [start.0.clone(), middle.0.clone()];
            for internal in [start, middle] {
                let bus = net
                    .buses_mut()
                    .iter_mut()
                    .find(|b| b.id.eq_ignore_ascii_case(&internal.0))
                    .unwrap();
                if !remaining.contains_key(&internal) {
                    bus.terminals.retain(|t| t != &internal.1);
                }
            }
            net.buses_mut().retain(|b| {
                !internal_buses.contains(&b.id.to_ascii_lowercase())
                    || b.location.is_some()
                    || remaining
                        .keys()
                        .any(|(bus, _)| b.id.eq_ignore_ascii_case(bus))
            });
        }
        if net.lines().len() == before {
            break;
        }
    }
    net
}

fn electrical_node(net: &MulticonductorNetwork, bus: &str, terminal: &str) -> Node {
    let bus = net.bus(bus).unwrap();
    if bus.grounded.iter().any(|g| g == terminal) {
        return (String::new(), "earth".into());
    }
    let terminal = terminal.parse::<u32>().map_or_else(
        |_| (bus.terminals.iter().position(|t| t == terminal).unwrap() + 1).to_string(),
        |n| n.to_string(),
    );
    node(&bus.id, &terminal)
}

// Resolve a compiler-generated ideal-source helper back to its unique
// phase-A parent. OpenDSS may put the helper on a private bus with local node 1
// or preserve the parent's phase node 2/3; the phasor offset proves the mapping.
fn split_ideal_source_parent<'a>(
    net: &'a MulticonductorNetwork,
    source: &powerio_dist::VoltageSource,
    terminal: &str,
) -> Option<(&'a powerio_dist::VoltageSource, String)> {
    if !source.name.starts_with("_pio_ideal_")
        || source.terminal_map.len() != 1
        || source.terminal_map[0] != terminal
        || !matches!(terminal.parse::<u32>().ok(), Some(1..=3))
        || source.v_magnitude.len() != 1
        || source.v_angle.len() != 1
        || !source.v_magnitude[0].is_finite()
        || source.v_magnitude[0] <= 0.0
        || !source.v_angle[0].is_finite()
    {
        return None;
    }
    let earth_referenced = |candidate: &powerio_dist::VoltageSource| {
        candidate
            .reference_terminal
            .as_ref()
            .is_none_or(|reference| {
                net.bus(&candidate.bus)
                    .is_some_and(|bus| bus.grounded.iter().any(|ground| ground == reference))
            })
    };
    if !earth_referenced(source) {
        return None;
    }
    let candidates: Vec<_> = net
        .sources()
        .iter()
        .filter(|candidate| {
            !candidate.name.starts_with("_pio_ideal_")
                && candidate.terminal_map.len() == 1
                && candidate.terminal_map[0].parse::<u32>().ok() == Some(1)
                && candidate.v_magnitude.len() == 1
                && candidate.v_angle.len() == 1
                && candidate.v_magnitude[0].is_finite()
                && candidate.v_magnitude[0] > 0.0
                && candidate.v_angle[0].is_finite()
                && earth_referenced(candidate)
        })
        .collect();
    let [candidate] = candidates.as_slice() else {
        return None;
    };
    let base = Complex64::from_polar(candidate.v_magnitude[0], candidate.v_angle[0]);
    let phase = Complex64::from_polar(source.v_magnitude[0], source.v_angle[0]);
    let tolerance = 1e-9 * base.norm().max(phase.norm()).max(1.0);
    let (parent_terminal, _) = [
        ("2", -std::f64::consts::TAU / 3.0),
        ("3", std::f64::consts::TAU / 3.0),
    ]
    .into_iter()
    .find(|(_, offset)| (phase - base * Complex64::from_polar(1.0, *offset)).norm() <= tolerance)?;
    // A private helper bus numbers its only phase as 1; older split
    // representations may retain the parent's phase terminal directly.
    if terminal != "1" && terminal != parent_terminal {
        return None;
    }
    Some((*candidate, parent_terminal.to_owned()))
}

fn has_split_ideal_children(
    net: &MulticonductorNetwork,
    primary: &powerio_dist::VoltageSource,
) -> bool {
    net.sources().iter().any(|candidate| {
        candidate.name.starts_with("_pio_ideal_")
            && candidate
                .terminal_map
                .first()
                .and_then(|terminal| split_ideal_source_parent(net, candidate, terminal))
                .is_some_and(|(parent, _)| {
                    parent.name.eq_ignore_ascii_case(&primary.name)
                        && parent.bus.eq_ignore_ascii_case(&primary.bus)
                        && parent.terminal_map == primary.terminal_map
                })
    })
}

fn source_node(
    net: &MulticonductorNetwork,
    source: &powerio_dist::VoltageSource,
    terminal: &str,
) -> Node {
    let electrical = electrical_node(net, &source.bus, terminal);
    if electrical.0.is_empty() {
        return electrical;
    }
    let generated_identity = generated_source_identity(&source.bus);
    // Three-terminal generated sources and one-terminal parents that own
    // split ideal-source children share one identity across RAVENS/OpenDSS.
    // A standalone one-phase primary stays physical so impedance corruption
    // cannot be hidden by normalization.
    let split_ideal = source.bus.to_ascii_lowercase().starts_with("_pio_ideal_")
        || generated_identity.as_deref().is_some_and(|identity| {
            identity.starts_with("_pio_ideal_")
                || source.name.to_ascii_lowercase().starts_with("_pio_ideal_")
        });
    // MG-RAVENS keeps its importer-owned EMF bus when CIM expands a
    // three-phase EnergySource into one source record per phase. Its reserved
    // namespace is sufficient provenance; OpenDSS one-phase primaries still
    // require three terminals or matching split-ideal children.
    let generated_ravens = source.bus.to_ascii_lowercase().starts_with("_pio_ravens_");
    let generated_primary = generated_identity.is_some()
        && (generated_ravens
            || source.terminal_map.len() == 3
            || has_split_ideal_children(net, source));
    let generated = split_ideal || generated_primary;
    if generated {
        let split_parent = split_ideal_source_parent(net, source, terminal);
        let identity = split_parent.as_ref().map_or_else(
            || {
                generated_identity
                    .clone()
                    .unwrap_or_else(|| source.name.to_ascii_lowercase())
            },
            |(parent, _)| {
                generated_source_identity(&parent.bus)
                    .unwrap_or_else(|| parent.name.to_ascii_lowercase())
            },
        );
        let mapped_terminal = split_parent
            .as_ref()
            .map_or(electrical.1.as_str(), |(_, terminal)| terminal.as_str());
        node(&format!("_pio_source_emf_{identity}"), mapped_terminal)
    } else {
        electrical
    }
}

fn constraints(net: &MulticonductorNetwork) -> BTreeMap<(Node, Node), Complex64> {
    let mut result = BTreeMap::new();
    for source in net.sources() {
        assert_eq!(source.terminal_map.len(), source.v_magnitude.len());
        assert_eq!(source.terminal_map.len(), source.v_angle.len());
        let reference = source.reference_terminal.as_ref().map_or_else(
            || (String::new(), "earth".into()),
            |t| source_node(net, source, t),
        );
        for ((terminal, &magnitude), &angle) in source
            .terminal_map
            .iter()
            .zip(&source.v_magnitude)
            .zip(&source.v_angle)
        {
            let phase = source_node(net, source, terminal);
            let emf = Complex64::from_polar(magnitude, angle);
            if phase == reference {
                assert_eq!(
                    emf,
                    Complex64::default(),
                    "nonzero voltage across identical terminals"
                );
                continue;
            }
            if let Some(prior) = result.insert((phase.clone(), reference.clone()), emf) {
                assert!(
                    (prior - emf).norm() <= 1e-9,
                    "inconsistent duplicate source constraints: source {} at bus {} terminal {} \
                     ({phase:?} against {reference:?}) states {emf} where another states {prior}",
                    source.name,
                    source.bus,
                    terminal,
                );
            }
        }
    }
    result
}

pub fn source_constraint_differences(
    a: &MulticonductorNetwork,
    b: &MulticonductorNetwork,
    what: &str,
) -> Vec<String> {
    let a = constraints(a);
    let b = constraints(b);
    let mut differences = Vec::new();
    if a.keys().ne(b.keys()) {
        differences.push(format!(
            "{what}: source terminal constraints: expected {:?}, actual {:?}",
            a.keys().collect::<Vec<_>>(),
            b.keys().collect::<Vec<_>>(),
        ));
    }
    for (key, emf) in a {
        if let Some(actual) = b.get(&key) {
            let error = (emf - actual).norm();
            if !error.is_finite() || error > 1e-9 * emf.norm().max(1.0) {
                differences.push(format!(
                    "{what}: source phasor at {key:?}: expected {emf:?}, actual {actual:?}, error {error}"
                ));
            }
        }
    }
    differences
}

#[allow(dead_code)] // The CLI matrix records differences without aborting its report.
pub fn assert_source_constraints(a: &MulticonductorNetwork, b: &MulticonductorNetwork, what: &str) {
    let differences = source_constraint_differences(a, b, what);
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

/// Eliminate a transformer leakage/cancelling-line pair only after proving its
/// differential impedance is zero and its internal ports have no other use.
/// For two floating conductors, equal opposite currents make the differential
/// impedance z11 + z22 - z12 - z21; no ground constraint is introduced.
#[allow(dead_code)] // The CLI suite includes this file for source constraints only.
pub fn contract_transformer_pairs(network: &MulticonductorNetwork) -> MulticonductorNetwork {
    let mut net = network.clone();
    for index in 0..net.transformers().len() {
        let t = &net.transformers()[index];
        if t.phases != 1
            || t.windings.len() != 2
            || t.xsc_pct != [0.0]
            || t.windings[0].r_pct != 0.0
            || t.windings.iter().any(|w| {
                w.terminal_map.len() != 2
                    || w.conn != powerio_dist::DistWindingConn::Wye
                    || w.r_neutral.is_some_and(|r| r != 0.0)
                    || w.x_neutral.is_some_and(|x| x != 0.0)
            })
            || t.extras.iter().any(|(key, value)| match key.as_str() {
                "ppm_antifloat" => {
                    value.as_f64().or_else(|| value.as_str()?.parse().ok()) != Some(0.0)
                }
                _ => true,
            })
        {
            continue;
        }
        let secondary = &t.windings[1];
        let r = secondary.r_pct / 100.0 * (secondary.v_ref * secondary.tap).powi(2)
            / secondary.s_rating;
        if !r.is_finite() || r <= 0.0 {
            continue;
        }
        let grounded_return = grounded(&net, &node(&secondary.bus, &secondary.terminal_map[1]));
        let count = if grounded_return { 1 } else { 2 };
        let usage = uses(&net);
        if secondary.terminal_map[..count].iter().any(|terminal| {
            let port = node(&secondary.bus, terminal);
            usage.get(&port) != Some(&2) || grounded(&net, &port)
        }) {
            continue;
        }
        let Some((line_index, line)) = net.lines().iter().enumerate().find(|(_, line)| {
            line.bus_from.eq_ignore_ascii_case(&secondary.bus)
                && line.terminal_map_from == secondary.terminal_map[..count]
                && line.terminal_map_to.len() == count
                && !line.bus_to.eq_ignore_ascii_case(&secondary.bus)
        }) else {
            continue;
        };
        let code = net.linecode(&line.linecode).unwrap();
        if code.n_conductors != count
            || [
                &code.x_series,
                &code.g_from,
                &code.g_to,
                &code.b_from,
                &code.b_to,
            ]
            .iter()
            .any(|m| m.iter().flatten().any(|&v| v != 0.0))
        {
            continue;
        }
        let differential = if count == 1 {
            code.r_series[0][0]
        } else {
            code.r_series[0][0] + code.r_series[1][1] - code.r_series[0][1] - code.r_series[1][0]
        } * line.length;
        if (differential + r).abs() > 1e-12 * r {
            continue;
        }
        let mut terminals = line.terminal_map_to.clone();
        if grounded_return {
            let Some(ground) = net.bus(&line.bus_to).unwrap().grounded.first() else {
                continue;
            };
            terminals.push(ground.clone());
        }
        let internal_bus = secondary.bus.clone();
        let destination = line.bus_to.clone();
        let code_name = line.linecode.clone();
        let secondary = &mut net.transformers_mut()[index].windings[1];
        secondary.bus = destination;
        secondary.terminal_map = terminals;
        secondary.r_pct = 0.0;
        net.lines_mut().remove(line_index);
        if !net
            .lines()
            .iter()
            .any(|line| line.linecode.eq_ignore_ascii_case(&code_name))
        {
            net.line_codes_mut()
                .retain(|code| !code.name.eq_ignore_ascii_case(&code_name));
        }
        let remaining = uses(&net);
        net.buses_mut().retain(|bus| {
            !bus.id.eq_ignore_ascii_case(&internal_bus)
                || bus.location.is_some()
                || remaining
                    .keys()
                    .any(|(name, _)| name.eq_ignore_ascii_case(&bus.id))
        });
    }
    net
}

#[cfg(test)]
mod source_node_tests {
    use super::*;
    use powerio_dist::{DistBus, VoltageSource};

    fn split_source_network(angle: f64) -> MulticonductorNetwork {
        let mut net = MulticonductorNetwork::default();
        net.buses_mut()
            .push(DistBus::new("sourcebus", vec!["1".into()]));
        let mut emf = DistBus::new(
            "_pio_vsource__pio_ideal_1_emf",
            vec!["2".into(), "0".into()],
        );
        emf.grounded.push("0".into());
        net.buses_mut().push(emf);
        net.sources_mut().push(VoltageSource::new(
            "source",
            "sourcebus",
            vec!["1".into()],
            vec![230.0],
            vec![0.0],
        ));
        net.sources_mut().push(VoltageSource::new(
            "_pio_ideal_1",
            "_pio_vsource__pio_ideal_1_emf",
            vec!["2".into()],
            vec![230.0],
            vec![angle],
        ));
        net
    }

    #[test]
    fn three_phase_generated_sources_share_identity_across_importer_prefixes() {
        let phases = vec!["1".into(), "2".into(), "3".into()];
        let mut ravens = MulticonductorNetwork::default();
        ravens
            .buses_mut()
            .push(DistBus::new("_pio_ravens_source_emf", phases.clone()));
        ravens.sources_mut().push(VoltageSource::new(
            "source",
            "_pio_ravens_source_emf",
            phases,
            vec![230.0; 3],
            vec![
                0.0,
                -std::f64::consts::TAU / 3.0,
                std::f64::consts::TAU / 3.0,
            ],
        ));

        // OpenDSS splits the balanced source into a phase-A parent plus
        // phase-B/C ideal-source helpers on their own generated buses. The
        // parent can also carry a numeric collision suffix.
        let mut dss = MulticonductorNetwork::default();
        dss.buses_mut()
            .push(DistBus::new("_pio_vsource_source_emf_1", vec!["1".into()]));
        dss.sources_mut().push(VoltageSource::new(
            "source",
            "_pio_vsource_source_emf_1",
            vec!["1".into()],
            vec![230.0],
            vec![0.0],
        ));
        for (name, bus, angle) in [
            (
                "_pio_ideal_1",
                "_pio_vsource__pio_ideal_1_emf",
                -std::f64::consts::TAU / 3.0,
            ),
            (
                "_pio_ideal_2",
                "_pio_vsource__pio_ideal_2_emf",
                std::f64::consts::TAU / 3.0,
            ),
        ] {
            let mut helper_bus = DistBus::new(bus, vec!["1".into(), "0".into()]);
            helper_bus.grounded.push("0".into());
            dss.buses_mut().push(helper_bus);
            dss.sources_mut().push(VoltageSource::new(
                name,
                bus,
                vec!["1".into()],
                vec![230.0],
                vec![angle],
            ));
        }

        let expected = node("_pio_source_emf_source", "1");
        assert_eq!(source_node(&ravens, &ravens.sources()[0], "1"), expected);
        assert_eq!(source_node(&dss, &dss.sources()[0], "1"), expected);
        assert_eq!(
            source_node(&dss, &dss.sources()[1], "1"),
            node("_pio_source_emf_source", "2")
        );
        assert_eq!(
            source_node(&dss, &dss.sources()[2], "1"),
            node("_pio_source_emf_source", "3")
        );
    }

    #[test]
    fn split_ideal_phases_on_shared_vsource_bus_share_parent_identity() {
        let mut net = MulticonductorNetwork::default();
        let bus = "_pio_vsource_source_emf";
        let mut source_bus =
            DistBus::new(bus, vec!["1".into(), "2".into(), "3".into(), "0".into()]);
        source_bus.grounded.push("0".into());
        net.buses_mut().push(source_bus);

        net.sources_mut().push(VoltageSource::new(
            "source",
            bus,
            vec!["1".into()],
            vec![230.0],
            vec![0.0],
        ));
        net.sources_mut().push(VoltageSource::new(
            "_pio_ideal_1",
            bus,
            vec!["2".into()],
            vec![230.0],
            vec![-std::f64::consts::TAU / 3.0],
        ));
        net.sources_mut().push(VoltageSource::new(
            "_pio_ideal_2",
            bus,
            vec!["3".into()],
            vec![230.0],
            vec![std::f64::consts::TAU / 3.0],
        ));

        let identity = "_pio_source_emf_source";
        assert_eq!(
            source_node(&net, &net.sources()[0], "1"),
            node(identity, "1")
        );
        assert_eq!(
            source_node(&net, &net.sources()[1], "2"),
            node(identity, "2")
        );
        assert_eq!(
            source_node(&net, &net.sources()[2], "3"),
            node(identity, "3")
        );
    }

    #[test]
    fn ideal_named_sources_on_ordinary_bus_keep_physical_identity() {
        let mut net = MulticonductorNetwork::default();
        let bus = "sourcebus";
        let mut source_bus =
            DistBus::new(bus, vec!["1".into(), "2".into(), "3".into(), "0".into()]);
        source_bus.grounded.push("0".into());
        net.buses_mut().push(source_bus);

        net.sources_mut().push(VoltageSource::new(
            "source",
            bus,
            vec!["1".into()],
            vec![230.0],
            vec![0.0],
        ));
        net.sources_mut().push(VoltageSource::new(
            "_pio_ideal_1",
            bus,
            vec!["2".into()],
            vec![230.0],
            vec![-std::f64::consts::TAU / 3.0],
        ));
        net.sources_mut().push(VoltageSource::new(
            "_pio_ideal_2",
            bus,
            vec!["3".into()],
            vec![230.0],
            vec![std::f64::consts::TAU / 3.0],
        ));

        assert_eq!(source_node(&net, &net.sources()[0], "1"), node(bus, "1"));
        assert_eq!(source_node(&net, &net.sources()[1], "2"), node(bus, "2"));
        assert_eq!(source_node(&net, &net.sources()[2], "3"), node(bus, "3"));
    }

    #[test]
    fn ravens_emf_bus_keeps_identity_when_cim_splits_phases_into_sources() {
        let mut net = MulticonductorNetwork::default();
        let bus = "_pio_ravens_source_emf";
        net.buses_mut().push(DistBus::new(
            bus,
            vec!["1".into(), "2".into(), "3".into()],
        ));
        for (name, terminal, angle) in [
            ("source_A", "1", 0.0),
            ("source_B", "2", -std::f64::consts::TAU / 3.0),
            ("source_C", "3", std::f64::consts::TAU / 3.0),
        ] {
            net.sources_mut().push(VoltageSource::new(
                name,
                bus,
                vec![terminal.into()],
                vec![230.0],
                vec![angle],
            ));
        }
        for (source, terminal) in net.sources().iter().zip(["1", "2", "3"]) {
            assert_eq!(
                source_node(&net, source, terminal),
                node("_pio_source_emf_source", terminal)
            );
        }
    }

    #[test]
    fn primary_generated_source_keeps_its_electrical_bus_identity() {
        let mut net = MulticonductorNetwork::default();
        let bus = "_pio_vsource_source_emf";
        net.buses_mut().push(DistBus::new(bus, vec!["1".into()]));
        net.sources_mut().push(VoltageSource::new(
            "source",
            bus,
            vec!["1".into()],
            vec![230.0],
            vec![0.0],
        ));
        assert_eq!(source_node(&net, &net.sources()[0], "1"), node(bus, "1"));
    }

    #[test]
    fn split_ideal_phase_uses_parent_source_identity_when_phasor_matches() {
        let net = split_source_network(-std::f64::consts::TAU / 3.0);
        assert_eq!(
            source_node(&net, &net.sources()[1], "2"),
            node("_pio_source_emf_source", "2")
        );
    }

    #[test]
    fn split_ideal_phase_keeps_synthetic_identity_when_phasor_is_unrelated() {
        let net = split_source_network(0.0);
        assert_eq!(
            source_node(&net, &net.sources()[1], "2"),
            node("_pio_source_emf__pio_ideal_1", "2")
        );
    }

    #[test]
    fn split_ideal_phase_does_not_guess_between_multiple_parent_sources() {
        let mut net = split_source_network(-std::f64::consts::TAU / 3.0);
        net.sources_mut().push(VoltageSource::new(
            "other",
            "sourcebus",
            vec!["1".into()],
            vec![230.0],
            vec![0.0],
        ));
        assert_eq!(
            source_node(&net, &net.sources()[1], "2"),
            node("_pio_source_emf__pio_ideal_1", "2")
        );
    }
}

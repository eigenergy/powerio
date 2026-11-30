//! The channels of a typed load, injection, capacitor or winding connection.

use crate::{Configuration, MulticonductorNetwork};

/// One channel of a connection: the terminal its power enters and the
/// terminal it returns through, as positions in the element's terminal map.
/// `to` is `None` for a channel that returns through ground.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ConnectionChannel {
    pub from: usize,
    pub to: Option<usize>,
}

impl ConnectionChannel {
    const fn new(from: usize, to: Option<usize>) -> Self {
        Self { from, to }
    }
}

/// The channels of a connection of `terminal_count` terminals carrying
/// `channel_count` stated powers, one channel per power in power order:
///
/// - single phase or delta, two terminals and one power: the first terminal
///   to the second;
/// - wye or single phase, one terminal per power: each terminal to ground;
/// - wye with one terminal more than its powers: each phase terminal to the
///   neutral, the terminal at `neutral` or else the last;
/// - delta with two terminals per power: each consecutive pair, the first of
///   the pair to the second;
/// - two-phase open delta: adjacent pairs of the three ordered terminals;
/// - delta with one terminal per power: a ring, terminal `k` to terminal
///   `k + 1`, the last back to the first.
///
/// `neutral` is read only for a wye with an explicit neutral. The one
/// connection rule: the LinDist3Flow incidence, the GridLAB-D writer,
/// [`calc_element_connection`] (every load, capacitor, inverter, source and
/// transformer winding the multiconductor calculations connect) read it.
///
/// # Errors
/// A configuration and arity that describe none of these connections, or a
/// `neutral` position outside the terminal map.
pub fn calc_connection_channels(
    configuration: Configuration,
    terminal_count: usize,
    channel_count: usize,
    neutral: Option<usize>,
) -> Result<Vec<ConnectionChannel>, String> {
    let channels = match configuration {
        Configuration::SinglePhase | Configuration::Delta
            if terminal_count == 2 && channel_count == 1 =>
        {
            vec![ConnectionChannel::new(0, Some(1))]
        }
        Configuration::Wye | Configuration::SinglePhase if terminal_count == channel_count => (0
            ..terminal_count)
            .map(|terminal| ConnectionChannel::new(terminal, None))
            .collect(),
        Configuration::Wye if terminal_count == channel_count + 1 => {
            let neutral = neutral.unwrap_or(channel_count);
            if neutral >= terminal_count {
                return Err(format!(
                    "wye neutral position {neutral} is outside its {terminal_count} terminals"
                ));
            }
            (0..terminal_count)
                .filter(|&terminal| terminal != neutral)
                .map(|phase| ConnectionChannel::new(phase, Some(neutral)))
                .collect()
        }
        Configuration::Delta if channel_count > 0 && terminal_count == 2 * channel_count => (0
            ..channel_count)
            .map(|pair| ConnectionChannel::new(2 * pair, Some(2 * pair + 1)))
            .collect(),
        Configuration::Delta if terminal_count == 3 && channel_count == 2 => vec![
            ConnectionChannel::new(0, Some(1)),
            ConnectionChannel::new(1, Some(2)),
        ],
        Configuration::Delta if channel_count > 0 && terminal_count == channel_count => (0
            ..terminal_count)
            .map(|terminal| ConnectionChannel::new(terminal, Some((terminal + 1) % terminal_count)))
            .collect(),
        _ => {
            return Err(format!(
                "{configuration:?} connection with {terminal_count} terminals and {channel_count} channels is unsupported"
            ));
        }
    };
    Ok(channels)
}

/// Whether the LinDist3Flow model carries a connection: its
/// [`calc_connection_channels`] exist and need no explicit neutral and no
/// split delta, so every WYE channel returns through ground and a DELTA
/// connection is one terminal pair or the three phase ring. The one
/// LinDist3Flow connection rule: the instance shape check and the incidence
/// builder read it.
#[must_use]
pub fn lindist3flow_carries_connection(
    configuration: Configuration,
    terminal_count: usize,
    channel_count: usize,
) -> bool {
    calc_connection_channels(configuration, terminal_count, channel_count, None).is_ok_and(
        |channels| match configuration {
            Configuration::Wye => channels.iter().all(|channel| channel.to.is_none()),
            Configuration::Delta => {
                channels.len() == 1 || (channels.len() == 3 && terminal_count == 3)
            }
            _ => true,
        },
    )
}

/// The position of a WYE connection's explicit neutral in an element's
/// terminal map: the one mapped terminal whose role on the bus
/// ([`crate::calc_terminal_role`] over the network's terminal conventions)
/// is not a phase, ground terminal `0` included
/// ([`calc_mapped_neutral_position`]). `None` when every mapped terminal is
/// a phase.
///
/// # Errors
/// A bus the network does not declare, or more than one mapped terminal
/// that is not a phase.
pub fn calc_wye_neutral_position(
    network: &MulticonductorNetwork,
    bus: &str,
    terminal_map: &[String],
) -> Result<Option<usize>, String> {
    let declared = network
        .bus(bus)
        .ok_or_else(|| format!("bus `{bus}` is not declared"))?;
    calc_mapped_neutral_position(
        &declared.terminals,
        terminal_map,
        network.terminal_conventions(),
    )
    .map_err(|reason| format!("bus `{bus}` {reason}"))
}

/// The position in `terminal_map` of the one mapped terminal that is not a
/// phase of a bus with terminals `bus_terminals`: a terminal the bus does
/// not carry, or one whose [`crate::calc_terminal_role`] under
/// `conventions` is neutral or earth. `None` when every mapped terminal is a
/// phase. The one WYE neutral rule: [`calc_wye_neutral_position`] reads it
/// over a network, the BMOPF capacitor lowering over a document's bus.
///
/// # Errors
/// More than one mapped terminal that is not a phase.
pub fn calc_mapped_neutral_position<S: AsRef<str>>(
    bus_terminals: &[S],
    terminal_map: &[String],
    conventions: Option<&serde_json::Value>,
) -> Result<Option<usize>, String> {
    let mut nonphase = terminal_map
        .iter()
        .enumerate()
        .filter(|(_, terminal)| {
            !bus_terminals
                .iter()
                .any(|t| t.as_ref() == terminal.as_str())
                || crate::calc_terminal_role(bus_terminals, terminal, conventions)
                    != crate::TerminalRole::Phase
        })
        .map(|(position, _)| position);
    let neutral = nonphase.next();
    if nonphase.next().is_some() {
        return Err("maps more than one non-phase terminal: the WYE neutral is ambiguous".into());
    }
    Ok(neutral)
}

/// The channels of an element's connection at `bus` over its terminal map
/// ([`calc_connection_channels`]), with a WYE neutral found by
/// [`calc_wye_neutral_position`]. `channel_count` is the element's number of
/// stated powers or phases; `None` reads it from the map: a WYE has one
/// channel per phase terminal, a two terminal DELTA or single phase element
/// one channel, and any other DELTA one channel per terminal (a ring).
///
/// The one rule for which terminal pair each coil of a connection spans:
/// the multiconductor OPF, the capacitor primitive, the transformer
/// primitive and its ideal constraints read it.
///
/// # Errors
/// An undeclared bus, an ambiguous WYE neutral, or a connection
/// [`calc_connection_channels`] refuses.
pub fn calc_element_connection(
    network: &MulticonductorNetwork,
    bus: &str,
    terminal_map: &[String],
    configuration: Configuration,
    channel_count: Option<usize>,
) -> Result<Vec<ConnectionChannel>, String> {
    let neutral = if configuration == Configuration::Wye {
        calc_wye_neutral_position(network, bus, terminal_map)?
    } else {
        None
    };
    let count = terminal_map.len();
    let channels = channel_count.unwrap_or(match configuration {
        Configuration::Wye => count - usize::from(neutral.is_some()),
        _ if count == 2 => 1,
        _ => count,
    });
    calc_connection_channels(configuration, count, channels, neutral)
}

/// Orient a DELTA ring of channels: `+1` keeps each channel from terminal
/// `k` to the next terminal of the ring, `-1` returns each to the preceding
/// one. A ring of fewer than three channels has one orientation.
pub fn orient_delta_ring(channels: &mut [ConnectionChannel], direction: i8) {
    let n = channels.len();
    if direction >= 0 || n < 3 {
        return;
    }
    let positives: Vec<usize> = channels.iter().map(|channel| channel.from).collect();
    for (k, channel) in channels.iter_mut().enumerate() {
        channel.to = Some(positives[(k + n - 1) % n]);
    }
}

/// A capacitor bank's susceptance matrix, siemens, over its terminal map.
///
/// Each coil of the bank's connection ([`calc_element_connection`]: a WYE
/// coil from each phase to its neutral or to ground, a DELTA coil between
/// consecutive terminals or across a two terminal bank, a single phase coil
/// across its two terminals) carries an equal share of the rated reactive
/// power at its coil voltage:
///
/// ```text
/// b = q_rated / coils / V²,   V = v_nom / √3 (WYE with more than one terminal), v_nom otherwise
/// ```
///
/// The WYE nameplate is line to line when the bank has an explicit return
/// or several phases; a one terminal WYE bank states its coil voltage.
/// `None` for a configuration with no capacitor connection. The one
/// capacitor stamp: the multiconductor admittance matrix
/// (`powerio_matrix::calc_capacitor_primitive_admittance`), the PMD and PMD
/// MATHEMATICAL writers and the LinDist3Flow preparation read it.
///
/// # Errors
/// A nameplate that is not finite with a positive voltage, or a terminal map
/// its configuration cannot carry (an undeclared bus, an ambiguous WYE
/// neutral, a single phase bank without two terminals).
pub fn calc_capacitor_susceptance(
    network: &MulticonductorNetwork,
    capacitor: &crate::DistCapacitor,
) -> Result<Option<crate::model::ConductorMatrix>, String> {
    if !matches!(
        capacitor.configuration,
        Configuration::Wye | Configuration::Delta | Configuration::SinglePhase
    ) {
        return Ok(None);
    }
    if !capacitor.q_rated.is_finite() || !capacitor.v_nom.is_finite() || capacitor.v_nom <= 0.0 {
        return Err(format!(
            "capacitor `{}` states no finite nameplate reactive power at a positive voltage",
            capacitor.name
        ));
    }
    let terminals = capacitor.terminal_map.len();
    if capacitor.configuration == Configuration::SinglePhase && terminals != 2 {
        return Err(format!(
            "single phase capacitor `{}` maps {terminals} terminals",
            capacitor.name
        ));
    }
    let coils = calc_element_connection(
        network,
        &capacitor.bus,
        &capacitor.terminal_map,
        capacitor.configuration,
        None,
    )
    .map_err(|reason| format!("capacitor `{}`: {reason}", capacitor.name))?;
    let coil_voltage = if capacitor.configuration == Configuration::Wye && terminals > 1 {
        crate::electrical::calc_wye_phase_voltage(capacitor.v_nom)
    } else {
        capacitor.v_nom
    };
    let y = crate::electrical::calc_rated_admittance(
        capacitor.q_rated / (coils.len() as f64),
        coil_voltage,
    );
    Ok(Some(calc_coil_susceptance_matrix(
        terminals,
        &coils,
        &vec![y; coils.len()],
    )))
}

/// The susceptance matrix over `terminal_count` terminals of coils
/// `coils` with susceptances `susceptance` (one per coil, in coil order):
/// each coil adds its susceptance to its terminal's diagonal and, when it
/// returns through another terminal rather than ground, to that terminal's
/// diagonal and subtracts it between the two. The one capacitor coil
/// stamp: [`calc_capacitor_susceptance`], the BMOPF per coil capacitor
/// lowering and the OpenDSS common return capacitor bank read it.
///
/// # Panics
/// A coil terminal outside `terminal_count`, or a number of susceptances
/// other than the number of coils.
#[must_use]
pub fn calc_coil_susceptance_matrix(
    terminal_count: usize,
    coils: &[ConnectionChannel],
    susceptance: &[f64],
) -> crate::model::ConductorMatrix {
    assert_eq!(
        coils.len(),
        susceptance.len(),
        "one susceptance per capacitor coil"
    );
    let mut matrix = vec![vec![0.0; terminal_count]; terminal_count];
    for (coil, &y) in coils.iter().zip(susceptance) {
        matrix[coil.from][coil.from] += y;
        if let Some(to) = coil.to {
            matrix[to][to] += y;
            matrix[coil.from][to] -= y;
            matrix[to][coil.from] -= y;
        }
    }
    matrix
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(channels: &[ConnectionChannel]) -> Vec<(usize, Option<usize>)> {
        channels.iter().map(|c| (c.from, c.to)).collect()
    }

    #[test]
    fn every_connection_shape_has_one_channel_per_power() {
        let wye = calc_connection_channels(Configuration::Wye, 3, 3, None).unwrap();
        assert_eq!(pairs(&wye), [(0, None), (1, None), (2, None)]);
        let neutral = calc_connection_channels(Configuration::Wye, 4, 3, None).unwrap();
        assert_eq!(pairs(&neutral), [(0, Some(3)), (1, Some(3)), (2, Some(3))]);
        let first = calc_connection_channels(Configuration::Wye, 4, 3, Some(0)).unwrap();
        assert_eq!(pairs(&first), [(1, Some(0)), (2, Some(0)), (3, Some(0))]);
        let single = calc_connection_channels(Configuration::SinglePhase, 2, 1, None).unwrap();
        assert_eq!(pairs(&single), [(0, Some(1))]);
        let ring = calc_connection_channels(Configuration::Delta, 3, 3, None).unwrap();
        assert_eq!(pairs(&ring), [(0, Some(1)), (1, Some(2)), (2, Some(0))]);
        let stated = calc_connection_channels(Configuration::Delta, 4, 2, None).unwrap();
        assert_eq!(pairs(&stated), [(0, Some(1)), (2, Some(3))]);
        assert!(calc_connection_channels(Configuration::Wye, 5, 3, None).is_err());
        assert!(calc_connection_channels(Configuration::Wye, 4, 3, Some(4)).is_err());
        assert!(calc_connection_channels(Configuration::Delta, 5, 2, None).is_err());
    }
}

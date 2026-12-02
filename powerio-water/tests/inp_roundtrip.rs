//! EPANET `.inp` reading, echo, canonical round trip, and the SI view.
#![allow(clippy::float_cmp)] // stated values must read back exactly

use powerio_core::Source;
use powerio_water::hydraulics::{
    FlowDirection, HydraulicSnapshot, LinkLaw, NodeKind, ResistanceOptions,
};
use powerio_water::inp::{read_inp, write_inp};
use powerio_water::model::{
    FlowUnits, LinkStatus, PumpCharacteristic, StatusOverride, ValveKind, ValveSetting,
};
use powerio_water::{emit_inp, parse};

const FIXTURES: &[&str] = &["two_loop.inp", "feature_tour.inp"];

fn fixture(name: &str) -> String {
    let path = format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(path).unwrap()
}

fn parse_fixture(name: &str) -> powerio_core::PioModule<powerio_water::WaterNetwork> {
    let path = format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"));
    parse(Source::open(path).unwrap()).unwrap()
}

#[test]
fn same_format_emission_echoes_the_source_bytes() {
    for name in FIXTURES {
        assert_eq!(emit_inp(&parse_fixture(name)), fixture(name), "{name}");
    }
}

#[test]
fn canonical_write_reads_back_to_the_same_network() {
    for name in FIXTURES {
        let first = read_inp(&fixture(name)).unwrap().network;
        let text = write_inp(&first);
        let second = read_inp(&text).unwrap().network;
        assert_eq!(first, second, "{name}\n{text}");
        // The canonical text is a fixed point.
        assert_eq!(write_inp(&second), text, "{name}");
    }
}

#[test]
fn feature_tour_is_typed_as_stated() {
    let module = parse_fixture("feature_tour.inp");
    let net = module.value();
    assert_eq!(net.options.flow_units, FlowUnits::Gpm);
    assert_eq!(net.options.demand_multiplier, 1.5);
    assert_eq!(net.options.default_pattern.as_deref(), Some("1"));
    assert_eq!(net.times.duration, 86_400);
    assert_eq!(net.times.pattern_timestep, 7_200);

    let hill = net.junctions.iter().find(|j| j.id == "Hill Top").unwrap();
    assert_eq!(hill.demands[0].pattern.as_deref(), Some("day"));
    // [DEMANDS] replaces J21's junction-line demand, keeping categories.
    let j21 = net.junctions.iter().find(|j| j.id == "J21").unwrap();
    assert_eq!(j21.demands.len(), 2);
    assert_eq!(j21.demands[0].category.as_deref(), Some("residential"));
    assert_eq!(j21.demands[1].pattern, None);
    let j22 = net.junctions.iter().find(|j| j.id == "J22").unwrap();
    assert_eq!(j22.emitter_coefficient, Some(0.5));

    let pipe = |id: &str| net.pipes.iter().find(|p| p.id == id).unwrap();
    assert_eq!(pipe("P11").minor_loss, 0.5);
    assert_eq!(pipe("P12").status, LinkStatus::CheckValve);
    assert_eq!(pipe("P22").status, LinkStatus::Closed);
    assert_eq!(pipe("P31").minor_loss, 0.0);

    assert_eq!(
        net.pumps[0].characteristic,
        PumpCharacteristic::HeadCurve("C1".into())
    );
    assert_eq!(net.pumps[0].speed_pattern.as_deref(), Some("day"));
    assert_eq!(net.valves[0].kind, ValveKind::Prv);
    assert_eq!(net.valves[1].setting, ValveSetting::Value(12.0));
    assert_eq!(net.patterns[0].multipliers.len(), 12);
    assert_eq!(net.curves[0].kind.as_deref(), Some("PUMP"));
    assert_eq!(
        net.status[1],
        ("V2".into(), StatusOverride::Status(LinkStatus::Open))
    );
    assert_eq!(net.tanks[0].overflow, Some(false));

    let names: Vec<_> = net.retained.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["CONTROLS", "RULES", "ENERGY", "REPORT"]);
    assert_eq!(net.retained[1].lines.len(), 3);
    assert!(
        module.diagnostics().is_empty(),
        "{:?}",
        module.diagnostics()
    );
}

#[test]
fn malformed_and_inconsistent_sources_are_refused() {
    let base = fixture("two_loop.inp");
    let cases = [
        (
            base.replace("1    1     2     1000", "1    1     99    1000"),
            "VALIDATE.WATER.UNKNOWN_NODE",
        ),
        (
            base.replace("7     160    200", "7     160    200\n6     1      1"),
            "VALIDATE.WATER.DUPLICATE_ID",
        ),
        (base.replace("457.2", "4x7.2"), "PARSE.INP.MALFORMED"),
        (base.replace("CMH", "FURLONGS"), "PARSE.INP.MALFORMED"),
    ];
    for (text, code) in cases {
        let error = read_inp(&text).err().expect(code);
        assert_eq!(error.info().map(|i| i.code), Some(code), "{error}");
    }
}

#[test]
fn unknown_references_and_sections_are_reported() {
    let text = fixture("two_loop.inp")
        .replace("2     150    100", "2     150    100   nopattern")
        .replace("[END]", "[MYSTERY]\nkeep me\n[END]");
    let read = read_inp(&text).unwrap();
    let codes: Vec<_> = read
        .diagnostics
        .iter()
        .map(|d| d.code().to_owned())
        .collect();
    assert_eq!(
        codes,
        [
            "READ.INP.SECTION_RETAINED",
            "VALIDATE.WATER.UNKNOWN_REFERENCE"
        ]
    );
    assert!(write_inp(&read.network).contains("[MYSTERY]\nkeep me\n"));
}

#[test]
fn two_loop_snapshot_in_si() {
    let net = parse_fixture("two_loop.inp").into_value();
    let snap = HydraulicSnapshot::build(&net, 0, ResistanceOptions::default()).unwrap();
    assert_eq!(snap.nodes.len(), 7);
    let reservoir = snap
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::Reservoir)
        .unwrap();
    assert_eq!(reservoir.fixed_head, Some(210.0));
    // 100 m³/h at node 2.
    assert!((snap.nodes[0].demand - 100.0 / 3600.0).abs() < 1e-15);
    // Pipe 1: Hazen-Williams as EPANET states it, r = 4.727 L / (C^1.852
    // d^4.871) in feet and cfs, which is 10.66683 in metres and m³/s (the
    // rounded 10.667 is 1.6e-5 off: centimetres of head over long mains).
    let LinkLaw::Resistance {
        r,
        alpha,
        m,
        direction,
    } = snap.links[0].law
    else {
        panic!("pipe 1 is resistive")
    };
    let (ft, cfs) = (0.3048f64, 0.028_316_846_592f64);
    let si = 4.727 * ft.powf(4.871) / cfs.powf(1.852);
    assert!((si - 10.666_83).abs() < 1e-5);
    let expected = si * 1000.0 / (130f64.powf(1.852) * 0.4572f64.powf(4.871));
    assert!((r - expected).abs() < 1e-12 * expected);
    assert_eq!((alpha, m, direction), (1.852, 0.0, FlowDirection::Both));
}

#[test]
fn feature_tour_snapshot_applies_patterns_status_and_units() {
    let net = parse_fixture("feature_tour.inp").into_value();
    let gpm = FlowUnits::Gpm.to_m3_per_s();
    // t = 2 h: the "day" pattern is in its second period (1.2), and the
    // default pattern "1" applies to J12, which names none.
    let snap = HydraulicSnapshot::build(&net, 7_200, ResistanceOptions::default()).unwrap();
    let node = |id: &str| snap.nodes.iter().find(|n| n.id == id).unwrap();
    assert!((node("J11").demand - 150.0 * 1.2 * 1.5 * gpm).abs() < 1e-15);
    assert!((node("J12").demand - 150.0 * 1.5 * gpm).abs() < 1e-15);
    assert!((node("J21").demand - (100.0 * 1.2 + 50.0) * 1.5 * gpm).abs() < 1e-15);
    assert!((node("T1").fixed_head.unwrap() - 970.0 * 0.3048).abs() < 1e-12);
    let (k, gamma) = node("J22").emitter.unwrap();
    assert!((k - 0.5 * gpm / (0.3048_f64 / 0.4333).powf(0.5)).abs() < 1e-15 && gamma == 0.5);

    let link = |id: &str| &snap.links.iter().find(|l| l.id == id).unwrap().law;
    assert!(matches!(
        link("P12"),
        LinkLaw::Resistance {
            direction: FlowDirection::Forward,
            ..
        }
    ));
    assert!(matches!(link("P22"), LinkLaw::Closed));
    assert!(matches!(
        link("V1"),
        LinkLaw::Control {
            kind: ValveKind::Prv,
            ..
        }
    ));
    // V2 is fixed Open by [STATUS]: only its own minor loss (zero) remains.
    assert!(matches!(
        link("V2"),
        LinkLaw::Resistance { r: 0.0, m: 0.0, .. }
    ));
    // The pump runs at speed 1.2 from its pattern: a scales with s².
    let LinkLaw::PumpCurve { a, .. } = *link("PU9") else {
        panic!("pump")
    };
    assert!((a - 1.2f64.powi(2) * 1.333_34 * 250.0 * 0.3048).abs() < 1e-9);
    assert!(
        snap.diagnostics
            .iter()
            .any(|d| d.code() == "BUILD.WATER.ASSUMPTION")
    );
}

/// Tank storage reaches the snapshot in SI units.
#[test]
fn tank_geometry_in_si() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/feature_tour.inp"
    ))
    .unwrap();
    let net = powerio_water::inp::read_inp(&text).unwrap().network;
    let snap = powerio_water::hydraulics::HydraulicSnapshot::build(
        &net,
        0,
        powerio_water::hydraulics::ResistanceOptions::default(),
    )
    .unwrap();
    let [tank] = snap.tanks.as_slice() else {
        panic!("one tank expected")
    };
    assert_eq!(snap.nodes[tank.node].id, "T1");
    let ft = 0.3048;
    assert!((tank.initial_head - 970.0 * ft).abs() < 1e-9);
    assert!((tank.min_head - 950.0 * ft).abs() < 1e-9);
    assert!((tank.max_head - 1000.0 * ft).abs() < 1e-9);
    let d = 50.5 * ft;
    assert!((tank.area.unwrap() - std::f64::consts::FRAC_PI_4 * d * d).abs() < 1e-9);
}

/// `[ENERGY]` stays verbatim for writing and reaches the snapshot typed:
/// efficiency curves in SI flow and fractions, prices on their pattern.
#[test]
fn energy_section_reaches_the_snapshot() {
    use powerio_water::hydraulics::PumpEfficiency;
    let text = fixture("feature_tour.inp")
        .replace(
            " Global Efficiency   75\n Global Price        0.0\n",
            " Global Efficiency   75\n Global Price        0.1\n Pump PU9 Effic E1\n pump PU9 pattern day\n Demand Charge 4\n",
        )
        .replace(" C1   1500   250\n", " C1   1500   250\n E1   0 0\n E1   1500 80\n E1   3000 60\n");
    let net = read_inp(&text).unwrap().network;
    assert_eq!(
        write_inp(&net),
        write_inp(&read_inp(&write_inp(&net)).unwrap().network)
    );
    let energy = net.energy().unwrap();
    assert_eq!(energy.global_price, 0.1);
    assert_eq!(energy.demand_charge, 4.0);
    let pump = energy.pump("PU9").unwrap();
    assert_eq!(pump.efficiency_curve.as_deref(), Some("E1"));
    assert_eq!(pump.price_pattern.as_deref(), Some("day"));

    let gpm = FlowUnits::Gpm.to_m3_per_s();
    let step = net.times.pattern_timestep;
    let at = |time| HydraulicSnapshot::build(&net, time, ResistanceOptions::default()).unwrap();
    let snap = at(0);
    let [e] = snap.pump_energy.as_slice() else {
        panic!("one pump expected")
    };
    assert_eq!(snap.links[e.link].id, "PU9");
    let PumpEfficiency::Curve(points) = &e.efficiency else {
        panic!("{:?}", e.efficiency)
    };
    assert_eq!(points.len(), 3);
    assert!((points[1].0 - 1500.0 * gpm).abs() < 1e-12 && points[1].1 == 0.8);
    assert!((e.efficiency.at(750.0 * gpm) - 0.4).abs() < 1e-12);
    assert!((e.efficiency.at(2250.0 * gpm) - 0.7).abs() < 1e-12);
    assert_eq!(e.efficiency.at(1e9), 0.6);
    assert_eq!(e.efficiency.max(), 0.8);
    assert!((e.price - 0.1).abs() < 1e-12 && e.speed == 1.0);
    // Second pattern step: price and speed both follow `day` (1.2).
    let e = &at(step).pump_energy[0];
    assert!((e.price - 0.12).abs() < 1e-12 && (e.speed - 1.2).abs() < 1e-12);

    // Without `[ENERGY]`, EPANET's defaults.
    let plain = read_inp(&fixture("two_loop.inp")).unwrap().network;
    let defaults = plain.energy().unwrap();
    assert_eq!(defaults.global_efficiency, 75.0);
    assert_eq!(defaults.global_price, 0.0);

    let bad = fixture("feature_tour.inp").replace(" Global Price        0.0\n", " Global Cost 3\n");
    assert!(read_inp(&bad).unwrap().network.energy().is_err());
    let missing = text.replace(" Pump PU9 Effic E1\n", " Pump PU9 Effic E9\n");
    assert!(
        HydraulicSnapshot::build(
            &read_inp(&missing).unwrap().network,
            0,
            ResistanceOptions::default()
        )
        .is_err()
    );
}

/// An edit to a typed option or time reaches the canonical write, whether
/// the source stated that line or not; lines no edit touched stay verbatim.
#[test]
fn typed_option_and_time_edits_survive_the_canonical_write() {
    let path = format!(
        "{}/tests/data/epanet-examples/Net1.inp",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut net = read_inp(&std::fs::read_to_string(path).unwrap())
        .unwrap()
        .network;
    assert_eq!(net.options.flow_units, FlowUnits::Gpm);
    // Stated in the source: units and the pattern time step.
    net.options.flow_units = FlowUnits::Lps;
    net.times.pattern_timestep = 900;
    // Not stated (Net1 relies on the defaults): a demand multiplier.
    net.options.demand_multiplier = 1.25;
    let text = write_inp(&net);
    let back = read_inp(&text).unwrap().network;
    assert_eq!(back.options.flow_units, FlowUnits::Lps);
    assert_eq!(back.times.pattern_timestep, 900);
    assert_eq!(back.options.demand_multiplier, 1.25);
    // Untouched lines keep their stated text.
    assert_eq!(back.times.duration, net.times.duration);
    assert_eq!(back.times.hydraulic_timestep, 3_600);
    assert!(text.contains("Hydraulic\tTimestep 1:00\n"), "{text}");
    assert!(text.contains("Quality\tTimestep 0:05\n"), "{text}");
    // A removed default pattern is not written back.
    let mut net = back;
    net.options.default_pattern = None;
    let back = read_inp(&write_inp(&net)).unwrap().network;
    assert_eq!(back.options.default_pattern, None);
}

/// A pump's speed pattern sets its speed at each period, as EPANET's does:
/// it replaces `SPEED` and a `[STATUS]` setting rather than scaling them.
#[test]
fn a_speed_pattern_replaces_the_pump_speed() {
    let text = fixture("feature_tour.inp")
        .replace("SPEED 1.0  PATTERN day", "SPEED 2.0  PATTERN day")
        .replace(" PU9   Open", " PU9   1.5");
    let net = read_inp(&text).unwrap().network;
    let step = net.times.pattern_timestep;
    for (period, expected) in [(0, 1.0), (1, 1.2), (3, 1.6)] {
        let snap =
            HydraulicSnapshot::build(&net, period * step, ResistanceOptions::default()).unwrap();
        assert_eq!(snap.pump_energy[0].speed, expected, "period {period}");
    }
    // Without a pattern, the `[STATUS]` setting replaces `SPEED`.
    let net = read_inp(&text.replace("SPEED 2.0  PATTERN day", "SPEED 2.0"))
        .unwrap()
        .network;
    let snap = HydraulicSnapshot::build(&net, 0, ResistanceOptions::default()).unwrap();
    assert_eq!(snap.pump_energy[0].speed, 1.5);
}

/// EPANET's minimum volume is optional: a six-field tank reads it as zero.
#[test]
fn a_tank_without_a_minimum_volume_reads_it_as_zero() {
    let text = fixture("feature_tour.inp").replace(
        " T1    850    120      100     150     50.5  0       *         NO",
        " T1    850    120      100     150     50.5",
    );
    let net = read_inp(&text).unwrap().network;
    assert_eq!(net.tanks[0].min_volume, 0.0);
    assert_eq!(net.tanks[0].volume_curve, None);
}

/// A non-ASCII token in `[ENERGY]` is an unknown keyword, not a panic.
#[test]
fn a_non_ascii_energy_token_does_not_panic() {
    let text = fixture("feature_tour.inp").replace(
        " Global Efficiency   75\n",
        " Global Efficiency   75\n aÜÜ 1\n",
    );
    let net = read_inp(&text).unwrap().network;
    let _ = net.energy();
}

/// Pressures become head as EPANET converts them: 0.3048/0.4333 m per psi,
/// divided by the specific gravity.
#[test]
fn pressure_settings_follow_epanet_and_the_specific_gravity() {
    let setting = |text: &str| {
        let net = read_inp(text).unwrap().network;
        let snap = HydraulicSnapshot::build(&net, 0, ResistanceOptions::default()).unwrap();
        let v1 = snap.links.iter().find(|l| l.id == "V1").unwrap();
        let LinkLaw::Control { setting, .. } = v1.law else {
            panic!("{:?}", v1.law)
        };
        setting
    };
    let text = fixture("feature_tour.inp");
    let water = setting(&text);
    assert!((water - 40.0 * 0.3048 / 0.4333).abs() < 1e-12, "{water}");
    let brine = setting(&text.replace("Specific Gravity   1.0", "Specific Gravity   1.25"));
    assert!((brine - water / 1.25).abs() < 1e-12, "{brine}");
}

/// What the snapshot does not model is reported: pressure-driven demand,
/// a volume-curve tank, and operating state entries naming nothing.
#[test]
fn unmodelled_inputs_are_reported() {
    use powerio_water::hydraulics::OperatingState;
    let text = fixture("feature_tour.inp")
        .replace(
            " Emitter Exponent   0.5\n",
            " Emitter Exponent   0.5\n Demand Model PDA\n",
        )
        .replace(
            " T1    850    120      100     150     50.5  0       *         NO",
            " T1    850    120      100     150     50.5  0       C1        NO",
        );
    let net = read_inp(&text).unwrap().network;
    let state = OperatingState::new(
        vec![("NOPE".into(), StatusOverride::Status(LinkStatus::Closed))],
        vec![("T9".into(), 900.0)],
    );
    let snap =
        HydraulicSnapshot::build_with(&net, 0, ResistanceOptions::default(), &state).unwrap();
    let messages: Vec<String> = snap
        .diagnostics
        .iter()
        .map(|d| d.message().to_owned())
        .collect();
    let has = |needle: &str| messages.iter().any(|m| m.contains(needle));
    assert!(has("Demand Model PDA"), "{messages:?}");
    assert!(
        has("tank `T1` states its volume by a curve"),
        "{messages:?}"
    );
    assert!(has("link `NOPE`"), "{messages:?}");
    assert!(has("tank `T9`"), "{messages:?}");
}

/// EPANET's convergence options read as typed values and survive edits.
#[test]
fn convergence_options_are_typed() {
    use powerio_water::model::Unbalanced;
    let path = format!(
        "{}/tests/data/epanet-examples/Net1.inp",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut net = read_inp(&std::fs::read_to_string(path).unwrap())
        .unwrap()
        .network;
    assert_eq!(net.options.trials, 40);
    assert_eq!(net.options.accuracy, 0.001);
    assert_eq!(net.options.unbalanced, Unbalanced::Continue(10));
    net.options.trials = 100;
    net.options.unbalanced = Unbalanced::Stop;
    let back = read_inp(&write_inp(&net)).unwrap().network;
    assert_eq!(back.options.trials, 100);
    assert_eq!(back.options.unbalanced, Unbalanced::Stop);
    // The status-check schedule and damping.
    let src = fixture("two_loop.inp").replace(
        "[OPTIONS]",
        "[OPTIONS]\n CHECKFREQ 10\n MAXCHECK 20\n DAMPLIMIT 0.01",
    );
    let mut net = read_inp(&src).unwrap().network;
    assert_eq!(
        (
            net.options.check_freq,
            net.options.max_check,
            net.options.damp_limit
        ),
        (10, 20, 0.01)
    );
    net.options.check_freq = 4;
    let back = read_inp(&write_inp(&net)).unwrap().network;
    assert_eq!((back.options.check_freq, back.options.max_check), (4, 20));
    // Defaults where the file is silent, and a refused value.
    let bare = fixture("two_loop.inp");
    let net = read_inp(&bare).unwrap().network;
    assert_eq!(
        (net.options.trials, net.options.unbalanced),
        (200, Unbalanced::Stop)
    );
    assert!(read_inp(&bare.replace("[OPTIONS]", "[OPTIONS]\n Unbalanced Maybe")).is_err());
}

/// A pump curve that is not one point, or three starting at zero flow, is
/// EPANET's custom curve: a table in SI units, interpolated and extended
/// along its end segments.
#[test]
fn custom_pump_curves_become_tables() {
    use powerio_water::hydraulics::curve_segment;
    let text = fixture("feature_tour.inp").replace(
        " C1   1500   250\n",
        " C1   0   300\n C1   1000   280\n C1   2000   220\n C1   3000   100\n",
    );
    let net = read_inp(&text).unwrap().network;
    let snap = HydraulicSnapshot::build(&net, 0, ResistanceOptions::default()).unwrap();
    let pu9 = snap.links.iter().find(|l| l.id == "PU9").unwrap();
    let LinkLaw::PumpTable { points, speed } = &pu9.law else {
        panic!("{:?}", pu9.law)
    };
    assert_eq!(*speed, 1.0);
    let (gpm, ft) = (FlowUnits::Gpm.to_m3_per_s(), FlowUnits::Gpm.length_to_m());
    assert_eq!(points.len(), 4);
    assert!((points[1].0 - 1000.0 * gpm).abs() < 1e-12);
    assert!((points[1].1 - 280.0 * ft).abs() < 1e-12);
    // Within a segment, and beyond the last along its slope.
    let at = |q: f64| {
        let (h0, r) = curve_segment(points, q);
        h0 + r * q
    };
    assert!((at(1500.0 * gpm) - 250.0 * ft).abs() < 1e-9);
    assert!((at(3500.0 * gpm) - 40.0 * ft).abs() < 1e-9);
    // Heads must fall as flows rise.
    let rising = text.replace(" C1   2000   220\n", " C1   2000   290\n");
    let net = read_inp(&rising).unwrap().network;
    assert!(HydraulicSnapshot::build(&net, 0, ResistanceOptions::default()).is_err());
}

/// The EPANET rules a review against its source found missing, one each.
#[test]
fn epanet_input_rules() {
    use powerio_water::hydraulics::NodeKind;
    let base = fixture("two_loop.inp");
    let build = |text: &str| {
        let net = read_inp(text).unwrap().network;
        HydraulicSnapshot::build(&net, 0, ResistanceOptions::default()).unwrap()
    };

    // `[DEMANDS] MULTIPLY x` sets the demand multiplier.
    let net = read_inp(
        &base
            .replace("Demand Multiplier  1.0\n", "")
            .replace("[OPTIONS]", "[DEMANDS]\nMULTIPLY 2\n\n[OPTIONS]"),
    )
    .unwrap()
    .network;
    assert_eq!(net.options.demand_multiplier, 2.0);

    // Quoted IDs in controls, and clock times before 1 AM.
    let text = base
        .replace("1    1     2     1000", "\"P 1\" 1 2 1000")
        .replace(
            "[TIMES]",
            "[CONTROLS]\nLINK \"P 1\" CLOSED AT CLOCKTIME 0:30 AM\n\n[TIMES]",
        );
    let net = read_inp(&text).unwrap().network;
    let c = net.controls().unwrap();
    assert_eq!(c[0].link, "P 1");
    assert_eq!(
        c[0].condition,
        powerio_water::controls::ControlCondition::ClockTime(1_800)
    );

    // Pressures in kPa with SI flow units, divided by the specific gravity.
    let text = base.replace("Units              CMH", "Units CMH\nPressure KPA");
    let net = read_inp(&text).unwrap().network;
    assert!((net.options.pressure_to_m() - 0.3048 / (6.894_757 * 0.4333)).abs() < 1e-15);

    // VISCOSITY below 1e-3 is the viscosity itself (m²/s in SI).
    let net = read_inp(&base.replace("[OPTIONS]", "[OPTIONS]\nViscosity 1.0e-6"))
        .unwrap()
        .network;
    assert_eq!(net.options.viscosity, 1.0e-6);

    // The hydraulic step runs no longer than the report step.
    let net = read_inp(&base.replace(
        "[TIMES]",
        "[TIMES]\nHydraulic Timestep 2:00\nReport Timestep 1:00",
    ))
    .unwrap()
    .network;
    assert_eq!(net.times.effective_hydraulic_timestep(), 3_600);

    // A reservoir keeps its stated head as its elevation under a pattern.
    let snap = build(
        &base
            .replace("1     210\n", "1     210   P\n")
            .replace("[OPTIONS]", "[PATTERNS]\nP 0.5\n\n[OPTIONS]"),
    );
    let r = snap.nodes.iter().find(|n| n.id == "1").unwrap();
    assert_eq!((r.elevation, r.fixed_head), (210.0, Some(105.0)));

    // IDs EPANET would refuse are reported; [ROUGHNESS] is no unknown section.
    let long = "J".repeat(32);
    let read = read_inp(
        &base
            .replace("7     160    200", &format!("{long} 160 200"))
            .replace("6    6     7", &format!("6    6     {long}"))
            .replace("8    7     5", &format!("8    {long}     5"))
            .replace("[OPTIONS]", "[ROUGHNESS]\n\n[OPTIONS]"),
    )
    .unwrap();
    let codes: Vec<&str> = read
        .diagnostics
        .iter()
        .map(powerio_core::Diagnostic::code)
        .collect();
    assert!(codes.contains(&"VALIDATE.WATER.EPANET_LIMIT"), "{codes:?}");
    assert!(!codes.contains(&"READ.INP.SECTION_RETAINED"), "{codes:?}");

    // A tank of zero diameter is a reservoir.
    let tour = fixture("feature_tour.inp").replace(
        " T1    850    120      100     150     50.5  0       *         NO",
        " T1    850    120      100     150     0     0       *         NO",
    );
    let snap = build(&tour);
    assert!(snap.tanks.is_empty(), "{:?}", snap.tanks);
    assert_eq!(
        snap.nodes.iter().find(|n| n.id == "T1").unwrap().kind,
        NodeKind::Reservoir
    );

    // POWER makes a pump constant power whatever the keyword order, and
    // [STATUS] OPEN runs a pump at its nominal speed.
    let net = read_inp(
        &fixture("feature_tour.inp").replace("HEAD C1  SPEED 1.0  PATTERN day", "POWER 5  HEAD C1"),
    )
    .unwrap()
    .network;
    assert_eq!(net.pumps[0].characteristic, PumpCharacteristic::Power(5.0));
    let snap = build(&fixture("feature_tour.inp").replace("SPEED 1.0  PATTERN day", "SPEED 1.2"));
    assert_eq!(snap.pump_energy[0].speed, 1.0);
}

/// A constant-power pump's law in SI: 8.814 ft·cfs per hp, kW in SI files,
/// and the speed cubed.
#[test]
fn constant_power_pumps() {
    let law = |src: &str| {
        let net = read_inp(src).unwrap().network;
        let snap = HydraulicSnapshot::build(&net, 0, ResistanceOptions::default()).unwrap();
        let pump = snap.links.iter().find(|l| l.id == "9").unwrap();
        match pump.law {
            LinkLaw::PumpPower { k } => k,
            ref other => panic!("{other:?}"),
        }
    };
    let net1 = fixture("epanet-examples/Net1.inp");
    let hp = net1.replace("HEAD 1\t;", "POWER 20\t;");
    let ft_cfs = 0.3048 * 0.028_316_846_592;
    assert!((law(&hp) - 8.814 * 20.0 * ft_cfs).abs() < 1e-12);
    // 20 hp is 14.914 kW, in LPS.
    let kw = hp
        .replace("POWER 20\t;", "POWER 14.914\t;")
        .replace("Units              \tGPM", "Units LPS");
    assert!((law(&kw) - 8.814 * 20.0 * ft_cfs).abs() < 1e-12);
    let slow = hp.replace("POWER 20\t;", "POWER 20 SPEED 0.5\t;");
    assert!((law(&slow) - 8.814 * 20.0 * ft_cfs / 8.0).abs() < 1e-12);
    assert!(
        read_inp(&hp.replace("POWER 20", "POWER 0"))
            .ok()
            .and_then(
                |r| HydraulicSnapshot::build(&r.network, 0, ResistanceOptions::default()).ok()
            )
            .is_none()
    );
}

/// A comment in `[COORDINATES]` that names an EPSG code states the
/// coordinates' system; a canonical write keeps it, and other comments, or
/// a code elsewhere, state nothing.
#[test]
fn a_coordinates_comment_names_the_coordinate_system() {
    let source = fixture("two_loop.inp");
    let with =
        |comment: &str| source.replacen("[COORDINATES]", &format!("[COORDINATES]\n;{comment}"), 1);

    let named = read_inp(&with("EPSG:7855 GDA2020 / MGA zone 55"))
        .unwrap()
        .network;
    assert_eq!(named.coordinate_system.as_deref(), Some("EPSG:7855"));
    let text = write_inp(&named);
    assert!(text.contains("[COORDINATES]\n;EPSG:7855\n"), "{text}");
    assert_eq!(read_inp(&text).unwrap().network, named);

    let lower = read_inp(&with("  epsg:28356")).unwrap().network;
    assert_eq!(lower.coordinate_system.as_deref(), Some("EPSG:28356"));

    for comment in ["Node X-Coord Y-Coord", "EPSG:", "EPSG:x55", "see EPSG:7855"] {
        let none = read_inp(&with(comment)).unwrap().network;
        assert_eq!(none.coordinate_system, None, "{comment}");
    }
    let elsewhere = source.replacen("[TITLE]", "[TITLE]\n;EPSG:7855", 1);
    assert_eq!(
        read_inp(&elsewhere).unwrap().network.coordinate_system,
        None
    );
    assert_eq!(read_inp(&source).unwrap().network.coordinate_system, None);
}

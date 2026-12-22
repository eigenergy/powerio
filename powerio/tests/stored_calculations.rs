//! Stored round trips for the calculation kinds, formulation solutions, and
//! the multiconductor operating point series.
//! Every kind writes byte stably, reads back, and has a committed fixture.

use std::sync::Arc;

use powerio::BranchSusceptanceFormula;
use powerio::{BalancedNetwork, PioValue};
use powerio_core::{PioModule, TimePoint};
use powerio_prob::{
    AcBusSpecification, AcOpfInstance, AcOpfSolution, AcPfInstance, AcPfSolution, AcScucSolution,
    DcBusSpecification, DcOpfInstance, DcOpfSolution, DcPfInstance, DcPfSolution,
    LinDist3FlowBuildOptions, LinDist3FlowOpfInstance, LinDist3FlowOpfSolution,
    LinDist3FlowOpfValues, LinDist3FlowPfInstance, LinDist3FlowPfSolution,
    LinDist3FlowPreparationActionKind, LinDist3FlowUnsupported, McAcOpfInstance, McAcOpfSolution,
    McAcPfInstance, McAcPfSolution, Objective, ObjectiveTerm, Residuals, ScucDeviceOutputs,
    ScucNetworkOutputs, Termination, ThreeWindingTransformerTerminalActivePower,
    ThreeWindingTransformerTerminalPower,
};
use powerio_tx::{
    Branch, Bus, BusId, BusType, GenCost, Generator, Impedance, Load, Transformer3W, Winding,
};

mod helpers;
use helpers::{deserialize_module_text as deserialize, serialize_module_text as serialize};

fn network() -> BalancedNetwork {
    let mut bus1 = Bus::new(BusId(1), BusType::Ref, 230.0);
    bus1.vm = 1.01;
    let bus2 = Bus::new(BusId(2), BusType::Pq, 230.0);
    let mut net = BalancedNetwork::in_memory(
        "calc",
        100.0,
        vec![bus1, bus2],
        vec![Branch::new(BusId(1), BusId(2), 0.01, 0.1)],
    );
    net.loads_mut().push(Load::new(BusId(2), 40.0, 10.0));
    let mut generator = Generator::new(BusId(1));
    generator.pg = 42.0;
    generator.pmax = 100.0;
    generator.cost = Some(GenCost::new(2, 0.0, 0.0, vec![0.01, 10.0, 0.0]));
    net.generators_mut().push(generator);
    net
}

fn mc_network() -> powerio_dist::MulticonductorNetwork {
    let mut net = powerio_dist::MulticonductorNetwork::named("calc-mc");
    net.buses_mut().push(powerio_dist::DistBus::new(
        "src",
        vec!["1".into(), "2".into(), "3".into()],
    ));
    net.sources_mut().push(powerio_dist::VoltageSource::new(
        "vs",
        "src",
        vec!["1".into(), "2".into(), "3".into()],
        vec![240.0, 240.0, 240.0],
        vec![0.0, -2.094, 2.094],
    ));
    net
}

fn mc_line_network() -> powerio_dist::MulticonductorNetwork {
    let terminal = vec!["a".to_owned()];
    let mut net = powerio_dist::MulticonductorNetwork::named("calc-mc-line");
    net.buses_mut()
        .push(powerio_dist::DistBus::new("src", terminal.clone()));
    net.buses_mut()
        .push(powerio_dist::DistBus::new("load", terminal.clone()));
    net.line_codes_mut().push(powerio_dist::DistLineCode::new(
        "lc",
        vec![vec![0.1]],
        vec![vec![0.05]],
    ));
    let mut line = powerio_dist::DistLine::new(
        "line",
        "src",
        "load",
        terminal.clone(),
        terminal.clone(),
        "lc",
        1.0,
    );
    line.i_max = Some(vec![4.0]);
    net.lines_mut().push(line);
    net.sources_mut().push(powerio_dist::VoltageSource::new(
        "vs",
        "src",
        terminal,
        vec![240.0],
        vec![0.0],
    ));
    net
}

fn initial_point(net: &BalancedNetwork) -> powerio_prob::OperatingPoint<BalancedNetwork> {
    powerio_prob::BalancedOperatingPointBuilder::for_point(net.clone())
        .load_active_powers(vec![40.0])
        .generator_active_powers(vec![42.0])
        .build_point()
        .unwrap()
}

fn round_trip(value: PioValue, label: &str) -> String {
    let type_name = value.type_name().to_owned();
    let module = PioModule::new(value);
    let text = serialize(&module).unwrap();
    let raw: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(raw["value"]["type"], type_name);
    let back = deserialize(&text).unwrap();
    assert_eq!(back.value().type_name(), type_name);
    assert_eq!(
        serialize(&back).unwrap(),
        text,
        "{label} is not byte stable"
    );
    // These cases exercise each balanced instance and solution envelope. The
    // three-winding-only fixture has no branch for this migration control.
    let path = match type_name.as_str() {
        "powerio.DcPfInstance"
        | "powerio.AcPfInstance"
        | "powerio.DcOpfInstance"
        | "powerio.AcOpfInstance"
        | "powerio.AcScucInstance" => Some("/value/data/network"),
        "powerio.DcPfSolution"
        | "powerio.AcPfSolution"
        | "powerio.DcOpfSolution"
        | "powerio.AcOpfSolution"
        | "powerio.SocwrOpfSolution"
        | "powerio.AcScucSolution" => Some("/value/data/instance/network"),
        _ => None,
    };
    if let Some(path) = path
        && !raw.pointer(path).unwrap()["branches"]
            .as_array()
            .unwrap()
            .is_empty()
    {
        helpers::thermal_migration::check(&text, &[path]);
    }
    text
}

/// A DC and an AC power flow instance document the published PowerIO 0.11.6
/// wrote from a two bus case: 40 MW of load at bus 2 and an in service HVDC
/// line sending 10 MW from bus 1 and delivering 9.5 MW to bus 2. That release
/// left HVDC lines out of the power flow specifications and wrote no HVDC
/// treatment.
const LEGACY_DC_PF: &str =
    include_str!("../../tests/data/pio-ir/0.11.6/hvdc-dc-pf-instance.pio.json");
const LEGACY_AC_PF: &str =
    include_str!("../../tests/data/pio-ir/0.11.6/hvdc-ac-pf-instance.pio.json");

/// The network of the legacy documents, built in memory: [`network`] plus the
/// HVDC line.
fn hvdc_network() -> BalancedNetwork {
    let mut net = network();
    let mut line = powerio_tx::Hvdc::new(BusId(1), BusId(2));
    line.pf = 10.0;
    line.pt = 9.5;
    net.hvdc_mut().push(line);
    net
}

fn dc_net_active_power(instance: &DcPfInstance, row: usize) -> f64 {
    match instance.specifications()[row] {
        DcBusSpecification::NetActivePower { p_mw } => p_mw,
        other => panic!("bus row {row} states {other:?}"),
    }
}

fn ac_net_active_power(instance: &AcPfInstance, row: usize) -> f64 {
    match instance.specifications()[row] {
        AcBusSpecification::Pq { p, .. } | AcBusSpecification::Pv { p, .. } => p,
        other => panic!("bus row {row} states {other:?}"),
    }
}

fn stated_hvdc_treatment(text: &str, path: &[&str]) -> serde_json::Value {
    let raw: serde_json::Value = serde_json::from_str(text).unwrap();
    path.iter()
        .fold(raw["value"]["data"].clone(), |value, key| {
            value[*key].clone()
        })["hvdc_treatment"]
        .clone()
}

/// Remove `hvdc_treatment` from the instance at `path` below the value data,
/// as a document from a release before the field existed lacks it.
fn without_hvdc_treatment(text: &str, path: &[&str]) -> String {
    let mut raw: serde_json::Value = serde_json::from_str(text).unwrap();
    let mut instance = &mut raw["value"]["data"];
    for key in path {
        instance = &mut instance[*key];
    }
    assert!(
        instance
            .as_object_mut()
            .unwrap()
            .remove("hvdc_treatment")
            .is_some()
    );
    serde_json::to_string_pretty(&raw).unwrap()
}

#[test]
#[allow(clippy::float_cmp)] // Stated specifications compare exactly.
fn a_dc_pf_document_without_an_hvdc_treatment_keeps_the_calculation_it_denoted() {
    let raw: serde_json::Value = serde_json::from_str(LEGACY_DC_PF).unwrap();
    assert_eq!(raw["producer"]["version"], "0.11.6");
    assert!(raw["value"]["data"].get("hvdc_treatment").is_none());

    let module = deserialize(LEGACY_DC_PF).unwrap();
    let PioValue::DcPfInstance(instance) = module.value() else {
        panic!("expected a DC power flow instance");
    };
    assert_eq!(instance.network().hvdc().len(), 1);
    assert_eq!(instance.hvdc_treatment(), powerio_tx::HvdcTreatment::Ignore);
    // 0.11.6 states the 40 MW load alone; the 9.5 MW the line delivers is
    // not in the specification.
    assert_eq!(dc_net_active_power(instance, 1), -40.0);
    let replaced = instance
        .clone()
        .with_network(instance.network().clone())
        .unwrap();
    assert_eq!(dc_net_active_power(&replaced, 1), -40.0);

    // Written again, the document keeps the layout 0.11.6 wrote.
    let text = serialize(&module).unwrap();
    assert_eq!(stated_hvdc_treatment(&text, &[]), serde_json::Value::Null);
    let PioValue::DcPfInstance(back) = deserialize(&text).unwrap().value().clone() else {
        panic!("expected a DC power flow instance");
    };
    assert_eq!(back.hvdc_treatment(), powerio_tx::HvdcTreatment::Ignore);
    assert_eq!(dc_net_active_power(&back, 1), -40.0);

    // The same network built today carries the line.
    let fixed = DcPfInstance::from_network(instance.network().clone()).unwrap();
    assert_eq!(dc_net_active_power(&fixed, 1), -30.5);
}

#[test]
#[allow(clippy::float_cmp)] // Stated specifications compare exactly.
fn an_ac_pf_document_without_an_hvdc_treatment_keeps_the_calculation_it_denoted() {
    let raw: serde_json::Value = serde_json::from_str(LEGACY_AC_PF).unwrap();
    assert_eq!(raw["producer"]["version"], "0.11.6");
    assert!(raw["value"]["data"].get("hvdc_treatment").is_none());

    let module = deserialize(LEGACY_AC_PF).unwrap();
    let PioValue::AcPfInstance(instance) = module.value() else {
        panic!("expected an AC power flow instance");
    };
    assert_eq!(instance.hvdc_treatment(), powerio_tx::HvdcTreatment::Ignore);
    assert_eq!(
        instance.specifications()[1],
        AcBusSpecification::Pq { p: -40.0, q: -10.0 }
    );
    // Replacing the network with the identical one derives the same
    // specification, not -30.5 MW.
    let replaced = instance
        .clone()
        .with_network(instance.network().clone())
        .unwrap();
    assert_eq!(replaced.specifications(), instance.specifications());
    assert_eq!(ac_net_active_power(&replaced, 1), -40.0);
    // The DC conversion keeps the treatment too.
    let (dc, _) = instance.to_dc_pf();
    assert_eq!(dc.hvdc_treatment(), powerio_tx::HvdcTreatment::Ignore);
    let dc = dc.with_network(instance.network().clone()).unwrap();
    assert_eq!(dc_net_active_power(&dc, 1), -40.0);

    let text = serialize(&module).unwrap();
    assert_eq!(stated_hvdc_treatment(&text, &[]), serde_json::Value::Null);
}

#[test]
#[allow(clippy::float_cmp)] // Stated specifications compare exactly.
fn power_flow_instances_keep_their_hvdc_treatment_through_ir() {
    use powerio_tx::HvdcTreatment;
    for (treatment, token, bus_2) in [
        (
            HvdcTreatment::FixedInjection,
            serde_json::json!("fixed_injection"),
            -30.5,
        ),
        (HvdcTreatment::Ignore, serde_json::Value::Null, -40.0),
    ] {
        let dc = DcPfInstance::from_network_with_hvdc(hvdc_network(), treatment).unwrap();
        assert_eq!(dc_net_active_power(&dc, 1), bus_2);
        let text = round_trip(PioValue::DcPfInstance(dc), "dc_pf_hvdc");
        assert_eq!(stated_hvdc_treatment(&text, &[]), token);
        let PioValue::DcPfInstance(back) = deserialize(&text).unwrap().value().clone() else {
            panic!("expected a DC power flow instance");
        };
        assert_eq!(back.hvdc_treatment(), treatment);
        assert_eq!(dc_net_active_power(&back, 1), bus_2);
        let replaced = back.clone().with_network(back.network().clone()).unwrap();
        assert_eq!(dc_net_active_power(&replaced, 1), bus_2);

        let ac = AcPfInstance::from_network_with_hvdc(hvdc_network(), treatment).unwrap();
        assert_eq!(ac_net_active_power(&ac, 1), bus_2);
        let text = round_trip(PioValue::AcPfInstance(ac), "ac_pf_hvdc");
        assert_eq!(stated_hvdc_treatment(&text, &[]), token);
        let PioValue::AcPfInstance(back) = deserialize(&text).unwrap().value().clone() else {
            panic!("expected an AC power flow instance");
        };
        assert_eq!(back.hvdc_treatment(), treatment);
        let replaced = back.clone().with_network(back.network().clone()).unwrap();
        assert_eq!(ac_net_active_power(&replaced, 1), bus_2);
        assert_eq!(back.to_dc_pf().0.hvdc_treatment(), treatment);
    }
}

#[test]
fn only_a_fixed_injection_pf_instance_writes_the_hvdc_treatment() {
    // `ignore` is what a document without the field denotes, so an `ignore`
    // instance writes the layout earlier releases read; `fixed_injection`
    // states the field, which those releases reject rather than calculate
    // without the injections.
    use powerio_tx::HvdcTreatment;
    for (treatment, stated) in [
        (HvdcTreatment::Ignore, None),
        (HvdcTreatment::FixedInjection, Some("fixed_injection")),
    ] {
        let dc = DcPfInstance::from_network_with_hvdc(hvdc_network(), treatment).unwrap();
        let ac = AcPfInstance::from_network_with_hvdc(hvdc_network(), treatment).unwrap();
        for value in [PioValue::DcPfInstance(dc), PioValue::AcPfInstance(ac)] {
            let type_name = value.type_name().to_owned();
            let text = serialize(&PioModule::new(value)).unwrap();
            let raw: serde_json::Value = serde_json::from_str(&text).unwrap();
            let data = raw["value"]["data"].as_object().unwrap();
            assert_eq!(
                data.get("hvdc_treatment")
                    .and_then(serde_json::Value::as_str),
                stated,
                "{type_name} under {treatment:?}"
            );
            assert_eq!(
                data.contains_key("hvdc_treatment"),
                stated.is_some(),
                "{type_name} under {treatment:?}"
            );
        }
    }
}

#[test]
#[allow(clippy::float_cmp)] // Stated specifications compare exactly.
fn stored_pf_solutions_keep_the_hvdc_treatment_of_their_instance() {
    use powerio_tx::HvdcTreatment;
    let solution = |treatment| {
        let instance = DcPfInstance::from_network_with_hvdc(hvdc_network(), treatment).unwrap();
        DcPfSolution::new(
            Arc::new(instance),
            Termination::Converged,
            vec![0.0, -0.02],
            vec![40.0, -40.0],
            vec![40.0],
            vec![-40.0],
            Vec::new(),
        )
        .unwrap()
    };
    let instance_of = |text: &str| {
        let PioValue::DcPfSolution(back) = deserialize(text).unwrap().value().clone() else {
            panic!("expected a DC power flow solution");
        };
        back.instance().clone()
    };

    let text = round_trip(
        PioValue::DcPfSolution(solution(HvdcTreatment::FixedInjection)),
        "dc_pf_solution_hvdc",
    );
    assert_eq!(
        stated_hvdc_treatment(&text, &["instance"]),
        "fixed_injection"
    );
    let instance = instance_of(&text);
    assert_eq!(instance.hvdc_treatment(), HvdcTreatment::FixedInjection);
    assert_eq!(dc_net_active_power(&instance, 1), -30.5);

    // A solution document from before the field embeds an instance without
    // it, and that instance reads as it did then, whatever network it holds.
    let legacy = without_hvdc_treatment(&text, &["instance"]);
    let instance = instance_of(&legacy);
    assert_eq!(instance.hvdc_treatment(), HvdcTreatment::Ignore);
    assert_eq!(dc_net_active_power(&instance, 1), -40.0);

    // The AC solution embeds its instance the same way.
    let ac = AcPfInstance::from_network_with_hvdc(hvdc_network(), HvdcTreatment::Ignore).unwrap();
    let ac = AcPfSolution::new(
        Arc::new(ac),
        Termination::Converged,
        vec![1.01, 0.99],
        vec![0.0, -1.2],
        vec![40.5, -40.0],
        vec![10.4, -10.0],
        vec![40.5],
        vec![10.4],
        vec![-40.0],
        vec![-10.0],
        Vec::new(),
    )
    .unwrap();
    let text = serialize(&PioModule::new(PioValue::AcPfSolution(ac))).unwrap();
    assert_eq!(
        stated_hvdc_treatment(&text, &["instance"]),
        serde_json::Value::Null
    );
    let PioValue::AcPfSolution(back) = deserialize(&text).unwrap().value().clone() else {
        panic!("expected an AC power flow solution");
    };
    let instance = back.instance().clone();
    assert_eq!(instance.hvdc_treatment(), HvdcTreatment::Ignore);
    let replaced = instance
        .clone()
        .with_network(instance.network().clone())
        .unwrap();
    assert_eq!(ac_net_active_power(&replaced, 1), -40.0);
}

#[test]
fn every_instance_kind_round_trips() {
    let net = network();
    let objective = Objective::default().with_term(ObjectiveTerm::NetworkGeneratorCost);

    round_trip(
        PioValue::DcPfInstance(
            DcPfInstance::from_network(net.clone())
                .unwrap()
                .with_initial_point(initial_point(&net)),
        ),
        "dc_pf_instance",
    );
    round_trip(
        PioValue::AcPfInstance(AcPfInstance::from_network(net.clone()).unwrap()),
        "ac_pf_instance",
    );
    round_trip(
        PioValue::DcOpfInstance(
            DcOpfInstance::from_network(net.clone())
                .unwrap()
                .with_objective(objective.clone()),
        ),
        "dc_opf_instance",
    );
    round_trip(
        PioValue::AcOpfInstance(
            AcOpfInstance::from_network(net.clone())
                .unwrap()
                .with_objective(objective.clone()),
        ),
        "ac_opf_instance",
    );
    round_trip(
        PioValue::McAcPfInstance(McAcPfInstance::from_network(mc_network()).unwrap()),
        "mc_ac_pf_instance",
    );
    round_trip(
        PioValue::McAcOpfInstance(
            McAcOpfInstance::from_network(mc_network())
                .unwrap()
                .with_objective(objective),
        ),
        "mc_ac_opf_instance",
    );
    round_trip(
        PioValue::LinDist3FlowPfInstance(
            LinDist3FlowPfInstance::from_network(mc_network(), LinDist3FlowBuildOptions::default())
                .unwrap(),
        ),
        "lindist3flow_pf_instance",
    );
    round_trip(
        PioValue::LinDist3FlowOpfInstance(
            LinDist3FlowOpfInstance::from_network(
                mc_network(),
                LinDist3FlowBuildOptions::default(),
            )
            .unwrap(),
        ),
        "lindist3flow_opf_instance",
    );
}

#[test]
fn lindist3flow_preparation_reconstructs_from_the_preserved_source_network() {
    let mut network = mc_network();
    let terminals = vec!["1".to_owned(), "2".to_owned(), "3".to_owned()];
    network
        .buses_mut()
        .push(powerio_dist::DistBus::new("load", terminals.clone()));
    network
        .line_codes_mut()
        .push(powerio_dist::DistLineCode::new(
            "linecode",
            vec![
                vec![0.1, 0.0, 0.0],
                vec![0.0, 0.1, 0.0],
                vec![0.0, 0.0, 0.1],
            ],
            vec![
                vec![0.05, 0.0, 0.0],
                vec![0.0, 0.05, 0.0],
                vec![0.0, 0.0, 0.05],
            ],
        ));
    network.lines_mut().push(powerio_dist::DistLine::new(
        "line",
        "src",
        "load",
        terminals.clone(),
        terminals,
        "linecode",
        1.0,
    ));
    network.switches_mut().push(powerio_dist::DistSwitch::new(
        "tie",
        "src",
        "load",
        vec!["1".to_owned()],
        vec!["1".to_owned()],
        false,
    ));
    let options =
        LinDist3FlowBuildOptions::default().with_unsupported(LinDist3FlowUnsupported::Lower);
    let text = round_trip(
        PioValue::LinDist3FlowOpfInstance(
            LinDist3FlowOpfInstance::from_network(network, options).unwrap(),
        ),
        "prepared_lindist3flow_opf_instance",
    );
    let back = deserialize(&text).unwrap();
    let PioValue::LinDist3FlowOpfInstance(instance) = back.value() else {
        panic!("expected LinDist3Flow OPF instance");
    };

    assert_eq!(instance.source_network().switches().len(), 1);
    assert_eq!(instance.network().switches().as_slice(), []);
    assert!(
        instance.preparation().actions.iter().any(|action| {
            action.kind == LinDist3FlowPreparationActionKind::ClosedSwitchLowered
        })
    );
}

#[test]
fn ac_pf_instance_round_trip_keeps_explicit_bus_specifications() {
    let net = network();
    let specifications = vec![
        powerio_prob::AcBusSpecification::Reference { vm: 1.07, va: 8.0 },
        powerio_prob::AcBusSpecification::Pq { p: -37.5, q: -9.25 },
    ];
    let text = round_trip(
        PioValue::AcPfInstance(
            AcPfInstance::new(net, specifications.clone()).expect("explicit AC PF instance"),
        ),
        "ac_pf_instance_explicit_specifications",
    );
    let back = deserialize(&text).unwrap();
    let PioValue::AcPfInstance(back) = &back.value() else {
        panic!("expected an AC PF instance");
    };
    assert_eq!(back.specifications(), specifications);
}

fn three_winding_network() -> BalancedNetwork {
    let mut net = BalancedNetwork::in_memory(
        "three-winding-solutions",
        100.0,
        vec![
            Bus::new(BusId(1), BusType::Ref, 230.0),
            Bus::new(BusId(2), BusType::Pq, 115.0),
            Bus::new(BusId(3), BusType::Pq, 13.8),
        ],
        Vec::new(),
    );
    net.transformers_3w_mut().push(Transformer3W::new(
        [
            Winding::new(BusId(1)),
            Winding::new(BusId(2)),
            Winding::new(BusId(3)),
        ],
        [
            Impedance::new(0.0, 0.10, 100.0),
            Impedance::new(0.0, 0.12, 100.0),
            Impedance::new(0.0, 0.14, 100.0),
        ],
    ));
    let mut generator = Generator::new(BusId(1));
    generator.pmax = 200.0;
    generator.cost = Some(GenCost::new(2, 0.0, 0.0, vec![0.01, 10.0, 0.0]));
    net.generators_mut().push(generator);
    net
}

#[test]
fn socwr_solution_keeps_legacy_network_rating_meanings() {
    let instance = Arc::new(AcOpfInstance::from_network(network()).unwrap());
    let mut values = powerio_prob::solution::SocwrOpfValues::default();
    values.bus_voltage_magnitude_squared = vec![1.0; 2];
    values.branch_voltage_product_real = vec![1.0];
    values.branch_voltage_product_imaginary = vec![0.0];
    values.generator_active_power = vec![40.0];
    values.generator_reactive_power = vec![10.0];
    values.branch_from_active_flow = vec![40.0];
    values.branch_from_reactive_flow = vec![10.0];
    values.branch_to_active_flow = vec![-40.0];
    values.branch_to_reactive_flow = vec![-10.0];
    let solution = powerio_prob::solution::SocwrOpfSolution::new(
        instance,
        Termination::Converged,
        values,
        400.0,
    )
    .unwrap();
    round_trip(PioValue::SocwrOpfSolution(solution), "socwr legacy ratings");
}

#[test]
#[allow(clippy::too_many_lines)]
fn three_winding_terminal_powers_round_trip_on_every_balanced_solution() {
    let terminal_active_power =
        ThreeWindingTransformerTerminalActivePower::new([50.0, -30.0, -20.0]);
    let terminal_power =
        ThreeWindingTransformerTerminalPower::new([50.0, -30.0, -19.5], [8.0, -4.0, -3.5]);
    let net = three_winding_network();

    let dc_pf_instance = Arc::new(DcPfInstance::from_network(net.clone()).unwrap());
    let dc_pf = DcPfSolution::new(
        dc_pf_instance,
        Termination::Converged,
        vec![0.0; 3],
        vec![0.0; 3],
        Vec::new(),
        Vec::new(),
        vec![terminal_active_power],
    )
    .unwrap();
    let text = round_trip(PioValue::DcPfSolution(dc_pf), "dc_pf_three_winding_power");
    let back = deserialize(&text).unwrap();
    let PioValue::DcPfSolution(back) = &back.value() else {
        panic!("expected a DC PF solution");
    };
    assert_eq!(
        back.three_winding_transformer_terminal_active_powers(),
        &[terminal_active_power]
    );

    let dc_opf_instance = Arc::new(DcOpfInstance::from_network(net.clone()).unwrap());
    let dc_opf = DcOpfSolution::new(
        dc_opf_instance,
        Termination::Converged,
        vec![0.0; 3],
        vec![0.0; 3],
        Vec::new(),
        Vec::new(),
        vec![50.0],
        700.0,
        vec![terminal_active_power],
    )
    .unwrap();
    let text = round_trip(
        PioValue::DcOpfSolution(dc_opf),
        "dc_opf_three_winding_power",
    );
    let back = deserialize(&text).unwrap();
    let PioValue::DcOpfSolution(back) = &back.value() else {
        panic!("expected a DC OPF solution");
    };
    assert_eq!(
        back.three_winding_transformer_terminal_active_powers(),
        &[terminal_active_power]
    );

    let pf_instance = Arc::new(AcPfInstance::from_network(net.clone()).unwrap());
    let pf = AcPfSolution::new(
        pf_instance,
        Termination::Converged,
        vec![1.0; 3],
        vec![0.0; 3],
        vec![0.0; 3],
        vec![0.0; 3],
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        vec![terminal_power],
    )
    .unwrap();
    let text = round_trip(PioValue::AcPfSolution(pf), "ac_pf_three_winding_power");
    let back = deserialize(&text).unwrap();
    let PioValue::AcPfSolution(back) = &back.value() else {
        panic!("expected an AC PF solution");
    };
    assert_eq!(
        back.three_winding_transformer_terminal_powers(),
        &[terminal_power]
    );

    let opf_instance = Arc::new(AcOpfInstance::from_network(net.clone()).unwrap());
    let opf = AcOpfSolution::new(
        Arc::clone(&opf_instance),
        Termination::Converged,
        vec![1.0; 3],
        vec![0.0; 3],
        vec![0.0; 3],
        vec![0.0; 3],
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        vec![50.0],
        vec![8.0],
        750.0,
        vec![terminal_power],
    )
    .unwrap();
    let text = round_trip(PioValue::AcOpfSolution(opf), "ac_opf_three_winding_power");
    let back = deserialize(&text).unwrap();
    let PioValue::AcOpfSolution(back) = &back.value() else {
        panic!("expected an AC OPF solution");
    };
    assert_eq!(
        back.three_winding_transformer_terminal_powers(),
        &[terminal_power]
    );

    let mut values = powerio_prob::solution::SocwrOpfValues::default();
    values.bus_voltage_magnitude_squared = vec![1.0; 3];
    values.generator_active_power = vec![50.0];
    values.generator_reactive_power = vec![8.0];
    values.three_winding_transformer_terminal_powers = vec![terminal_power];
    let socwr = powerio_prob::solution::SocwrOpfSolution::new(
        opf_instance,
        Termination::Converged,
        values,
        700.0,
    )
    .unwrap();
    let text = round_trip(
        PioValue::SocwrOpfSolution(socwr),
        "socwr_three_winding_power",
    );
    let back = deserialize(&text).unwrap();
    let PioValue::SocwrOpfSolution(back) = &back.value() else {
        panic!("expected a SOCWR OPF solution");
    };
    assert_eq!(
        back.values().three_winding_transformer_terminal_powers,
        vec![terminal_power]
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn every_solution_kind_round_trips() {
    let net = network();

    let dc_pf = Arc::new(DcPfInstance::from_network(net.clone()).unwrap());
    round_trip(
        PioValue::DcPfSolution(
            DcPfSolution::new(
                dc_pf,
                Termination::Converged,
                vec![0.0, -0.02],
                vec![40.0, -40.0],
                vec![40.0],
                vec![-40.0],
                Vec::new(),
            )
            .unwrap()
            .with_producer("test-solver"),
        ),
        "dc_pf_solution",
    );

    let ac_pf = Arc::new(AcPfInstance::from_network(net.clone()).unwrap());
    round_trip(
        PioValue::AcPfSolution(
            AcPfSolution::new(
                ac_pf,
                Termination::Converged,
                vec![1.01, 0.99],
                vec![0.0, -1.2],
                vec![40.5, -40.0],
                vec![10.4, -10.0],
                vec![40.5],
                vec![10.4],
                vec![-40.0],
                vec![-10.0],
                Vec::new(),
            )
            .unwrap(),
        ),
        "ac_pf_solution",
    );

    let dc_opf = Arc::new(DcOpfInstance::from_network(net.clone()).unwrap());
    round_trip(
        PioValue::DcOpfSolution(
            DcOpfSolution::new(
                dc_opf,
                Termination::Converged,
                vec![0.0, -0.02],
                vec![40.0, -40.0],
                vec![40.0],
                vec![-40.0],
                vec![40.0],
                412.5,
                Vec::new(),
            )
            .unwrap(),
        ),
        "dc_opf_solution",
    );

    let ac_opf = Arc::new(AcOpfInstance::from_network(net.clone()).unwrap());
    round_trip(
        PioValue::AcOpfSolution(
            AcOpfSolution::new(
                ac_opf,
                Termination::IterationLimit,
                vec![1.01, 0.99],
                vec![0.0, -1.2],
                vec![40.5, -40.0],
                vec![10.4, -10.0],
                vec![40.5],
                vec![10.4],
                vec![-40.0],
                vec![-10.0],
                vec![40.5],
                vec![10.4],
                428.0,
                Vec::new(),
            )
            .unwrap(),
        ),
        "ac_opf_solution",
    );

    let mc_pf = Arc::new(McAcPfInstance::from_network(mc_network()).unwrap());
    round_trip(
        PioValue::McAcPfSolution(
            McAcPfSolution::new(
                mc_pf,
                Termination::Converged,
                vec![240.0, 239.9, 240.1],
                vec![0.0, -2.094, 2.094],
                vec![1000.0, 1000.0, 1000.0],
            )
            .unwrap(),
        ),
        "mc_ac_pf_solution",
    );

    let mc_opf = Arc::new(McAcOpfInstance::from_network(mc_network()).unwrap());
    round_trip(
        PioValue::McAcOpfSolution(
            McAcOpfSolution::new(
                mc_opf,
                Termination::Converged,
                vec![240.0, 239.9, 240.1],
                vec![0.0, -2.094, 2.094],
                vec![1000.0, 1000.0, 1000.0],
                Vec::new(),
                12.5,
            )
            .unwrap(),
        ),
        "mc_ac_opf_solution",
    );

    let lindist3flow = Arc::new(
        LinDist3FlowOpfInstance::from_network(mc_network(), LinDist3FlowBuildOptions::default())
            .unwrap(),
    );
    let mut values = LinDist3FlowOpfValues::default();
    values.terminal_voltage_magnitude_squared = vec![57_600.0, 57_552.01, 57_648.01];
    values.source_active_power = vec![1_000.0, 2_000.0, 3_000.0];
    values.source_reactive_power = vec![100.0, 200.0, 300.0];
    let mut residuals = Residuals::default();
    residuals.max_active_power_mismatch = Some(1.0e-8);
    let text = round_trip(
        PioValue::LinDist3FlowOpfSolution(
            LinDist3FlowOpfSolution::new(lindist3flow, Termination::Converged, values, 12.5)
                .unwrap()
                .with_residuals(residuals)
                .with_producer("test-conic-solver"),
        ),
        "lindist3flow_opf_solution",
    );
    let back = deserialize(&text).unwrap();
    let PioValue::LinDist3FlowOpfSolution(solution) = back.value() else {
        panic!("expected a LinDist3Flow OPF solution");
    };
    assert_eq!(solution.producer(), Some("test-conic-solver"));
    assert!((solution.objective() - 12.5).abs() < f64::EPSILON);
    assert_eq!(
        solution.terminal_voltage_magnitude_squared("src", "2"),
        Some(57_552.01)
    );
    assert_eq!(solution.residuals().max_active_power_mismatch, Some(1.0e-8));

    let fixed_dispatch = Arc::new(
        LinDist3FlowPfInstance::from_network(
            mc_line_network(),
            LinDist3FlowBuildOptions::default(),
        )
        .unwrap(),
    );
    let mut values = LinDist3FlowOpfValues::default();
    values.terminal_voltage_magnitude_squared = vec![57_600.0, 57_121.0];
    values.line_active_power = vec![1_000.0];
    values.line_reactive_power = vec![200.0];
    values.source_active_power = vec![1_000.0];
    values.source_reactive_power = vec![200.0];
    let text = round_trip(
        PioValue::LinDist3FlowPfSolution(
            LinDist3FlowPfSolution::new(fixed_dispatch, Termination::Converged, values)
                .unwrap()
                .with_producer("test-fixed-dispatch-solver"),
        ),
        "lindist3flow_pf_solution",
    );
    let back = deserialize(&text).unwrap();
    let PioValue::LinDist3FlowPfSolution(solution) = back.value() else {
        panic!("expected a fixed-dispatch LinDist3Flow solution");
    };
    assert_eq!(solution.producer(), Some("test-fixed-dispatch-solver"));
    assert_eq!(solution.limit_checks().len(), 2);
    assert!(solution.limit_checks().iter().all(|check| check.overloaded));
    assert!(
        solution
            .limit_checks()
            .iter()
            .all(|check| !check.constraint_enforced)
    );
}

/// SEC-9: the writer used to fold the default branch susceptance formula
/// (`SeriesSusceptance`) and a genuinely unmapped future variant into the
/// same wildcard arm, so every explicitly requested formula must still
/// round trip under its own name now that the arms are split.
#[test]
fn every_branch_susceptance_formula_round_trips_under_its_own_name() {
    for formula in [
        BranchSusceptanceFormula::SeriesSusceptance,
        BranchSusceptanceFormula::TapAdjustedReactance,
        BranchSusceptanceFormula::ReactanceOnly,
    ] {
        let instance = DcOpfInstance::from_network(network())
            .unwrap()
            .with_branch_susceptance_formula(formula);
        let text = round_trip(PioValue::DcOpfInstance(instance), "dc_opf_instance");
        let raw: serde_json::Value = serde_json::from_str(&text).unwrap();
        let back = deserialize(&text).unwrap();
        let PioValue::DcOpfInstance(back) = &back.value() else {
            panic!("expected the dc_opf_instance kind");
        };
        assert_eq!(
            back.branch_susceptance_formula(),
            formula,
            "{}",
            raw["value"]["data"]["approximation"]
        );
    }
}

/// SEC-8: externally defined residual fields still use the stored module's
/// nonfinite adapter and distinguish a stated NaN from an absent value.
#[test]
fn residuals_round_trip_every_nonfinite_value() {
    let net = network();
    let dc_opf = Arc::new(DcOpfInstance::from_network(net).unwrap());
    let solution = DcOpfSolution::new(
        dc_opf,
        Termination::Converged,
        vec![0.0, -0.02],
        vec![40.0, -40.0],
        vec![40.0],
        vec![-40.0],
        vec![40.0],
        412.5,
        Vec::new(),
    )
    .unwrap()
    .with_residuals({
        let mut residuals = Residuals::default();
        residuals.max_active_power_mismatch = Some(f64::NAN);
        residuals.max_reactive_power_mismatch = Some(f64::INFINITY);
        residuals
    });

    let module = PioModule::new(PioValue::DcOpfSolution(solution));
    let text = serialize(&module).unwrap();
    let back = deserialize(&text).unwrap();
    let PioValue::DcOpfSolution(back) = &back.value() else {
        panic!("expected the dc_opf_solution kind");
    };

    assert!(back.residuals().max_active_power_mismatch.unwrap().is_nan());
    assert_eq!(
        back.residuals().max_reactive_power_mismatch,
        Some(f64::INFINITY)
    );
    // Some(NAN) is distinct from None: a second solution with the mismatch
    // unstated must read back unstated, not as a smuggled-in NaN.
    let dc_opf = Arc::new(DcOpfInstance::from_network(network()).unwrap());
    let unstated = DcOpfSolution::new(
        dc_opf,
        Termination::Converged,
        vec![0.0, -0.02],
        vec![40.0, -40.0],
        vec![40.0],
        vec![-40.0],
        vec![40.0],
        412.5,
        Vec::new(),
    )
    .unwrap()
    .with_residuals({
        let mut residuals = Residuals::default();
        residuals.max_reactive_power_mismatch = Some(f64::NAN);
        residuals
    });
    let module = PioModule::new(PioValue::DcOpfSolution(unstated));
    let text = serialize(&module).unwrap();
    let back = deserialize(&text).unwrap();
    let PioValue::DcOpfSolution(back) = &back.value() else {
        panic!("expected the dc_opf_solution kind");
    };
    assert_eq!(back.residuals().max_active_power_mismatch, None);
    assert!(
        back.residuals()
            .max_reactive_power_mismatch
            .unwrap()
            .is_nan()
    );
}

/// An optimization solver distinguishes proving the constraints empty and
/// proving the objective unbounded from a plain numerical failure. Every
/// termination kind round trips through the stored document under its stable
/// snake_case name, so a consumer reading a stored solution can act on the
/// outcome the producer actually reached.
#[test]
fn every_termination_kind_round_trips() {
    for (termination, name) in [
        (Termination::Converged, "converged"),
        (Termination::IterationLimit, "iteration_limit"),
        (Termination::Infeasible, "infeasible"),
        (Termination::Unbounded, "unbounded"),
        (Termination::Failed, "failed"),
        (Termination::NotReported, "not_reported"),
    ] {
        let dc_opf = Arc::new(DcOpfInstance::from_network(network()).unwrap());
        let solution = DcOpfSolution::new(
            dc_opf,
            termination.clone(),
            vec![0.0, -0.02],
            vec![40.0, -40.0],
            vec![40.0],
            vec![-40.0],
            vec![40.0],
            412.5,
            Vec::new(),
        )
        .unwrap();
        let module = PioModule::new(PioValue::DcOpfSolution(solution));
        let text = serialize(&module).unwrap();
        let raw: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(raw["value"]["data"]["termination"]["kind"], name);
        let back = deserialize(&text).unwrap();
        let PioValue::DcOpfSolution(back) = &back.value() else {
            panic!("expected the dc_opf_solution kind");
        };
        assert_eq!(back.termination(), &termination);
    }
}

/// Objective derivatives and the two directional thermal multipliers round
/// trip without assuming a currency or collapsing two KKT multipliers into
/// one signed number.
#[test]
fn opf_economic_outputs_round_trip() {
    let dc_opf = Arc::new(DcOpfInstance::from_network(network()).unwrap());
    let solution = DcOpfSolution::new(
        dc_opf,
        Termination::Converged,
        vec![0.0, -0.02],
        vec![40.0, -40.0],
        vec![40.0],
        vec![-40.0],
        vec![40.0],
        412.5,
        Vec::new(),
    )
    .unwrap()
    .with_bus_active_power_marginals(vec![10.31, 12.05])
    .unwrap()
    .with_branch_thermal_limit_multipliers(vec![0.0], vec![1.74])
    .unwrap();
    let text = round_trip(PioValue::DcOpfSolution(solution), "dc_opf_solution");
    let back = deserialize(&text).unwrap();
    let PioValue::DcOpfSolution(back) = &back.value() else {
        panic!("expected the dc_opf_solution kind");
    };
    assert_eq!(back.bus_active_power_marginals(), Some(&[10.31, 12.05][..]));
    assert_eq!(
        back.bus_active_power_marginal(powerio_tx::BusId(2)),
        Some(12.05)
    );
    assert_eq!(back.branch_from_limit_multipliers(), Some(&[0.0][..]));
    let branch_id = back.instance().network().branches()[0]
        .uid
        .as_deref()
        .unwrap();
    assert_eq!(back.branch_to_limit_multiplier(branch_id), Some(1.74));

    let ac_opf = Arc::new(AcOpfInstance::from_network(network()).unwrap());
    let solution = AcOpfSolution::new(
        ac_opf,
        Termination::Converged,
        vec![1.01, 0.99],
        vec![0.0, -1.2],
        vec![40.5, -40.0],
        vec![10.4, -10.0],
        vec![40.5],
        vec![10.4],
        vec![-40.0],
        vec![-10.0],
        vec![40.5],
        vec![10.4],
        428.0,
        Vec::new(),
    )
    .unwrap()
    .with_bus_active_power_marginals(vec![11.2, 11.9])
    .unwrap()
    .with_bus_reactive_power_marginals(vec![0.0, 0.4])
    .unwrap()
    .with_branch_thermal_limit_multipliers(vec![0.3], vec![0.0])
    .unwrap();
    let text = round_trip(PioValue::AcOpfSolution(solution), "ac_opf_solution");
    let back = deserialize(&text).unwrap();
    let PioValue::AcOpfSolution(back) = &back.value() else {
        panic!("expected the ac_opf_solution kind");
    };
    assert_eq!(back.bus_active_power_marginals(), Some(&[11.2, 11.9][..]));
    assert_eq!(
        back.bus_reactive_power_marginal(powerio_tx::BusId(2)),
        Some(0.4)
    );
    assert_eq!(back.branch_from_limit_multipliers(), Some(&[0.3][..]));
    let branch_id = back.instance().network().branches()[0]
        .uid
        .as_deref()
        .unwrap();
    assert_eq!(back.branch_to_limit_multiplier(branch_id), Some(0.0));

    // A wrong length is refused at attachment, the same shape rule the
    // primal columns enforce.
    let dc_opf = Arc::new(DcOpfInstance::from_network(network()).unwrap());
    let solution = DcOpfSolution::new(
        dc_opf,
        Termination::Converged,
        vec![0.0, -0.02],
        vec![40.0, -40.0],
        vec![40.0],
        vec![-40.0],
        vec![40.0],
        412.5,
        Vec::new(),
    )
    .unwrap();
    assert!(
        solution
            .clone()
            .with_bus_active_power_marginals(vec![10.31])
            .is_err()
    );
    assert!(
        solution
            .with_branch_thermal_limit_multipliers(vec![-0.1], vec![0.0])
            .is_err()
    );
}

#[test]
fn the_multiconductor_series_round_trips() {
    let net = mc_network();
    let series = powerio_prob::MulticonductorOperatingPointBuilder::new(
        net,
        vec![
            TimePoint::new("h0", None).unwrap(),
            TimePoint::new("h1", None).unwrap(),
        ],
    )
    .terminal_voltage_magnitudes(vec![240.0, 240.0, 240.0, 239.0, 239.0, 239.0])
    .build()
    .unwrap();
    let text = round_trip(
        PioValue::from(series),
        "multiconductor operating point series",
    );
    let back = deserialize(&text).unwrap();
    let PioValue::TimeSeries(series) = &back.value() else {
        panic!("wrong kind");
    };
    assert_eq!(series.len(), 2);
    let PioValue::MulticonductorOperatingPoint(point) = series.get(1).unwrap() else {
        panic!("wrong element type");
    };
    assert_eq!(point.terminal_voltage_magnitude("src", "2"), Some(239.0));
}

#[test]
fn the_scuc_pair_round_trips_from_the_goc3_fixture() {
    let instance = goc3_instance();
    let periods = instance.inputs().interval_durations.len();
    let buses = instance.network().buses().len();
    let devices = instance.inputs().devices.len();
    let doc = round_trip(PioValue::AcScucInstance(instance), "ac_scuc_instance");

    let back = deserialize(&doc).unwrap();
    let PioValue::AcScucInstance(instance) = &back.value() else {
        panic!("wrong kind");
    };
    let mut network_outputs = ScucNetworkOutputs::default();
    network_outputs.bus_vm = vec![vec![1.0; buses]; periods];
    network_outputs.bus_va = vec![vec![0.0; buses]; periods];
    let mut device_outputs = ScucDeviceOutputs::default();
    device_outputs.on_status = vec![vec![true; devices]; periods];
    round_trip(
        PioValue::AcScucSolution(
            AcScucSolution::new(
                Arc::new(instance.clone()),
                Termination::Converged,
                network_outputs,
                device_outputs,
                Some(1.25e4),
            )
            .unwrap(),
        ),
        "ac_scuc_solution",
    );
}

fn goc3_instance() -> powerio_prob::AcScucInstance {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../powerio-prob/tests/data/goc3_small.json"
    );
    let text = std::fs::read_to_string(path).unwrap();
    let module = powerio::parse_with_options(
        powerio_core::Source::from_memory("goc3_small.json", text.into_bytes()).unwrap(),
        &powerio::ParseOptions::default()
            .format("goc3-json")
            .unwrap(),
    )
    .unwrap();
    let PioValue::AcScucInstance(instance) = module.into_value() else {
        panic!("GO Challenge 3 problem did not produce powerio.AcScucInstance");
    };
    instance
}

fn full_scuc_outputs(
    instance: &powerio_prob::AcScucInstance,
) -> (
    powerio_prob::ScucNetworkOutputs,
    powerio_prob::ScucDeviceOutputs,
) {
    let periods = instance.inputs().interval_durations.len();
    let float_series = |seed: f64, width: usize| {
        vec![
            (0..width)
                .map(|column| seed + column as f64 * 0.5)
                .collect();
            periods
        ]
    };
    let status_series = |value: bool, width: usize| vec![vec![value; width]; periods];
    let buses = instance.network().buses().len();
    let shunts = instance.inputs().shunts.len();
    let ac_lines = instance
        .inputs()
        .branch_switching_costs
        .iter()
        .filter(|row| row.id.component_type() == "branch")
        .count();
    let transformers = instance
        .inputs()
        .branch_switching_costs
        .iter()
        .filter(|row| row.id.component_type() == "transformer")
        .count();
    let dc_lines = instance.network().hvdc().len();
    let devices = instance.inputs().devices.len();
    let mut network_outputs = ScucNetworkOutputs::default();
    network_outputs.bus_vm = float_series(1.0, buses);
    network_outputs.bus_va = float_series(2.0, buses);
    network_outputs.shunt_step = vec![vec![3; shunts]; periods];
    network_outputs.ac_line_on_status = status_series(true, ac_lines);
    network_outputs.transformer_tm = float_series(5.0, transformers);
    network_outputs.transformer_ta = float_series(6.0, transformers);
    network_outputs.transformer_on_status = status_series(true, transformers);
    network_outputs.dc_line_pdc_fr = float_series(8.0, dc_lines);
    network_outputs.dc_line_qdc_fr = float_series(9.0, dc_lines);
    network_outputs.dc_line_qdc_to = float_series(10.0, dc_lines);
    let mut device_outputs = ScucDeviceOutputs::default();
    device_outputs.on_status = status_series(true, devices);
    device_outputs.startup_status = status_series(false, devices);
    device_outputs.shutdown_status = status_series(false, devices);
    device_outputs.p_on = float_series(14.0, devices);
    device_outputs.q = float_series(15.0, devices);
    device_outputs.p_reg_res_up = float_series(16.0, devices);
    device_outputs.p_reg_res_down = float_series(17.0, devices);
    device_outputs.p_syn_res = float_series(18.0, devices);
    device_outputs.p_nsyn_res = float_series(19.0, devices);
    device_outputs.p_ramp_res_up_online = float_series(20.0, devices);
    device_outputs.p_ramp_res_up_offline = float_series(21.0, devices);
    device_outputs.p_ramp_res_down_online = float_series(22.0, devices);
    device_outputs.p_ramp_res_down_offline = float_series(23.0, devices);
    device_outputs.q_res_up = float_series(24.0, devices);
    device_outputs.q_res_down = float_series(25.0, devices);
    (network_outputs, device_outputs)
}

/// Every output series the runtime structs define survives the round trip,
/// field by field, and the document spells exactly the series vocabulary the
/// defining crate exports.
#[test]
fn every_scuc_output_series_round_trips_under_its_exported_name() {
    let instance = goc3_instance();
    let (network_outputs, device_outputs) = full_scuc_outputs(&instance);
    let solution = AcScucSolution::new(
        Arc::new(instance),
        Termination::Converged,
        network_outputs.clone(),
        device_outputs.clone(),
        Some(4.25e3),
    )
    .unwrap();
    let text = serialize(&PioModule::new(PioValue::AcScucSolution(solution))).unwrap();

    let raw: serde_json::Value = serde_json::from_str(&text).unwrap();
    let serialized_network_outputs: Vec<&str> = raw["value"]["data"]["network_outputs"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let mut expected: Vec<&str> = powerio_prob::SCUC_NETWORK_OUTPUT_SERIES.to_vec();
    expected.sort_unstable();
    assert_eq!(serialized_network_outputs, expected);
    let serialized_device_outputs: Vec<&str> = raw["value"]["data"]["device_outputs"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let mut expected: Vec<&str> = powerio_prob::SCUC_DEVICE_OUTPUT_SERIES.to_vec();
    expected.sort_unstable();
    assert_eq!(serialized_device_outputs, expected);

    let back = deserialize(&text).unwrap();
    let PioValue::AcScucSolution(solution) = &back.value() else {
        panic!("wrong kind");
    };
    assert_eq!(*solution.network_outputs(), network_outputs);
    assert_eq!(*solution.device_outputs(), device_outputs);
}

/// Every multiconductor operating point quantity the runtime defines has a
/// stored spelling, so a point carrying generator powers survives the round
/// trip instead of losing the columns silently.
#[test]
fn every_multiconductor_quantity_round_trips() {
    let mut net = mc_network();
    net.generators_mut().push(powerio_dist::DistGenerator::new(
        "pv",
        "src",
        vec!["1".into(), "2".into()],
        powerio_dist::Configuration::Wye,
        vec![5_000.0, 5_000.0],
        vec![0.0, 0.0],
    ));
    let point = powerio_prob::MulticonductorOperatingPointBuilder::for_point(net)
        .terminal_voltage_magnitudes(vec![240.0, 240.0, 240.0])
        .terminal_voltage_angles(vec![0.0, -2.094, 2.094])
        .generator_active_powers(vec![4_000.0, 3_500.0])
        .generator_reactive_powers(vec![100.0, 50.0])
        .build_point()
        .unwrap();
    let text = round_trip(
        PioValue::MulticonductorOperatingPoint(point),
        "multiconductor operating point",
    );
    let back = deserialize(&text).unwrap();
    let PioValue::MulticonductorOperatingPoint(point) = &back.value() else {
        panic!("wrong kind");
    };
    assert_eq!(point.generator_active_power("pv", "2"), Some(3_500.0));
    assert_eq!(point.generator_reactive_power("pv", "1"), Some(100.0));
}

#[test]
fn existing_and_added_values_name_the_release() {
    for value in [
        PioValue::BalancedNetwork(network()),
        PioValue::McAcOpfInstance(McAcOpfInstance::from_network(mc_network()).unwrap()),
        PioValue::LinDist3FlowOpfInstance(
            LinDist3FlowOpfInstance::from_network(
                mc_network(),
                LinDist3FlowBuildOptions::default(),
            )
            .unwrap(),
        ),
    ] {
        let text = serialize(&PioModule::new(value)).unwrap();
        let document: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(document["version"], powerio::IR_VERSION);
        assert!(deserialize(&document.to_string()).is_ok());
    }
}

/// The `calc-mc` network with a WYE generator on the three phases and a
/// DELTA generator on the same terminals: six mapped terminals, six coils.
fn mc_generator_network() -> powerio_dist::MulticonductorNetwork {
    let mut net = mc_network();
    for (name, configuration) in [
        ("wye", powerio_dist::Configuration::Wye),
        ("delta", powerio_dist::Configuration::Delta),
    ] {
        net.generators_mut().push(powerio_dist::DistGenerator::new(
            name,
            "src",
            vec!["1".into(), "2".into(), "3".into()],
            configuration,
            Vec::new(),
            Vec::new(),
        ));
    }
    net
}

fn mc_generator_solution() -> McAcOpfSolution {
    McAcOpfSolution::new(
        Arc::new(McAcOpfInstance::from_network(mc_generator_network()).unwrap()),
        Termination::Converged,
        vec![240.0, 239.9, 240.1],
        vec![0.0, -2.094, 2.094],
        vec![1000.0, 1000.0, 1000.0],
        vec![10.0, 20.0, 30.0, 40.0, 50.0, 60.0],
        12.5,
    )
    .unwrap()
}

#[test]
fn a_mc_ac_opf_solution_keeps_its_per_coil_dispatch_through_ir() {
    let coils = vec![11.0, 21.0, 31.0, 90.0, 0.0, -4.0];
    let solution = mc_generator_solution()
        .with_generator_coil_active_powers(coils.clone())
        .unwrap();
    let text = round_trip(
        PioValue::McAcOpfSolution(solution),
        "mc_ac_opf_coil_dispatch",
    );
    let raw: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        raw["value"]["data"]["generator_coil_active_power"],
        serde_json::json!(coils)
    );
    let PioValue::McAcOpfSolution(back) = deserialize(&text).unwrap().into_value() else {
        panic!("expected a multiconductor AC OPF solution");
    };
    assert_eq!(back.generator_coil_active_powers(), Some(&coils[..]));
    assert_eq!(
        back.generator_active_powers(),
        &[10.0, 20.0, 30.0, 40.0, 50.0, 60.0][..]
    );

    // A column that disagrees with the generators' coils is refused.
    let mut short = raw;
    short["value"]["data"]["generator_coil_active_power"]
        .as_array_mut()
        .unwrap()
        .pop();
    let error = deserialize(&short.to_string()).unwrap_err().to_string();
    assert!(error.contains("6 coils"), "{error}");
}

#[test]
fn a_mc_ac_opf_document_without_per_coil_dispatch_reads_as_before() {
    // A solution with no per coil dispatch writes the document every 0.12
    // release wrote: the field is not stated.
    let text = round_trip(
        PioValue::McAcOpfSolution(mc_generator_solution()),
        "mc_ac_opf_no_coil_dispatch",
    );
    let raw: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(
        raw["value"]["data"]
            .as_object()
            .unwrap()
            .get("generator_coil_active_power")
            .is_none()
    );
    let PioValue::McAcOpfSolution(back) = deserialize(&text).unwrap().into_value() else {
        panic!("expected a multiconductor AC OPF solution");
    };
    assert_eq!(back.generator_coil_active_powers(), None);

    // The same document under the header a 0.12.2 build wrote still reads.
    let mut earlier = raw;
    earlier["version"] = serde_json::json!("0.12.2");
    let PioValue::McAcOpfSolution(back) = deserialize(&earlier.to_string()).unwrap().into_value()
    else {
        panic!("expected a multiconductor AC OPF solution");
    };
    assert_eq!(back.generator_coil_active_powers(), None);
    assert_eq!(back.generator_active_powers().len(), 6);
}

#[test]
fn initial_point_values_follow_their_identities_through_instances_and_solutions() {
    let mut net = network();
    net.generators_mut()[0].uid = Some("first".to_owned());
    let mut other = net.generators()[0].clone();
    other.uid = Some("second".to_owned());
    net.generators_mut().push(other);
    let mut reversed = net.clone();
    reversed.buses_mut().reverse();
    reversed.generators_mut().reverse();
    let point = powerio_prob::BalancedOperatingPointBuilder::for_point(reversed)
        .bus_voltage_magnitudes(vec![1.07, 0.93])
        .generator_active_powers(vec![28.0, 14.0])
        .generator_in_service(vec![false, true])
        .build_point()
        .unwrap();
    let dc = DcPfInstance::from_network(net.clone())
        .unwrap()
        .with_initial_point(point.clone());
    let solution = DcPfSolution::new(
        Arc::new(dc.clone()),
        Termination::Converged,
        vec![0.0, -0.02],
        vec![40.0, -40.0],
        vec![40.0],
        vec![-40.0],
        Vec::new(),
    )
    .unwrap();
    for value in [
        PioValue::DcPfInstance(dc),
        PioValue::AcPfInstance(
            AcPfInstance::from_network(net.clone())
                .unwrap()
                .with_initial_point(point.clone()),
        ),
        PioValue::DcOpfInstance(
            DcOpfInstance::from_network(net.clone())
                .unwrap()
                .with_initial_point(point.clone()),
        ),
        PioValue::AcOpfInstance(
            AcOpfInstance::from_network(net)
                .unwrap()
                .with_initial_point(point.clone()),
        ),
        PioValue::DcPfSolution(solution),
    ] {
        let text = round_trip(value, "reordered initial point");
        let module = deserialize(&text).unwrap();
        let got = match module.value() {
            PioValue::DcPfInstance(i) => i.initial_point(),
            PioValue::AcPfInstance(i) => i.initial_point(),
            PioValue::DcOpfInstance(i) => i.initial_point(),
            PioValue::AcOpfInstance(i) => i.initial_point(),
            PioValue::DcPfSolution(s) => {
                assert_eq!(s.bus_voltage_angle(BusId(2)), Some(-0.02));
                s.instance().initial_point()
            }
            _ => unreachable!(),
        }
        .unwrap();
        for id in [BusId(1), BusId(2)] {
            assert_eq!(
                got.bus_voltage_magnitude(id),
                point.bus_voltage_magnitude(id)
            );
        }
        for id in ["first", "second"] {
            assert_eq!(
                got.generator_active_power(id),
                point.generator_active_power(id)
            );
            assert_eq!(got.generator_in_service(id), point.generator_in_service(id));
        }
    }
}

#[test]
fn initial_point_voltages_follow_their_terminal_identities() {
    let net = mc_network();
    let mut reversed = net.clone();
    reversed.buses_mut()[0].terminals.reverse();
    let point = powerio_prob::MulticonductorOperatingPointBuilder::for_point(reversed)
        .terminal_voltage_magnitudes(vec![237.0, 240.0, 244.0])
        .build_point()
        .unwrap();
    for value in [
        PioValue::McAcPfInstance(
            McAcPfInstance::from_network(net.clone())
                .unwrap()
                .with_initial_point(point.clone()),
        ),
        PioValue::McAcOpfInstance(
            McAcOpfInstance::from_network(net)
                .unwrap()
                .with_initial_point(point.clone()),
        ),
    ] {
        let text = round_trip(value, "terminal initial point");
        let module = deserialize(&text).unwrap();
        let got = match module.value() {
            PioValue::McAcPfInstance(i) => i.initial_point(),
            PioValue::McAcOpfInstance(i) => i.initial_point(),
            _ => unreachable!(),
        }
        .unwrap();
        for name in ["1", "2", "3"] {
            assert_eq!(
                got.terminal_voltage_magnitude("src", name),
                point.terminal_voltage_magnitude("src", name)
            );
        }
    }
}

#[test]
fn initial_point_from_an_unrelated_same_size_network_is_rejected_before_writing() {
    let mut unrelated = network();
    unrelated.buses_mut()[1].id = BusId(9);
    unrelated.branches_mut()[0].to = BusId(9);
    unrelated.loads_mut()[0].bus = BusId(9);
    let point = powerio_prob::BalancedOperatingPointBuilder::for_point(unrelated)
        .bus_voltage_magnitudes(vec![1.0, 1.07])
        .build_point()
        .unwrap();
    let instance = AcOpfInstance::from_network(network())
        .unwrap()
        .with_initial_point(point);
    let err = serialize(&PioModule::new(PioValue::from(instance))).unwrap_err();
    assert_eq!(err.diagnostics()[0].code(), "EMIT.MODULE.SERIALIZE_FAILED");
    assert!(err.to_string().contains("bus_voltage_magnitude"));
}

#[test]
fn dc_ir_refuses_to_substitute_rederived_boundary_conditions() {
    for (angle, active) in [(25.0, -40.0), (0.0, -117.0)] {
        let ac = AcPfInstance::new(
            network(),
            vec![
                AcBusSpecification::Reference { vm: 1.0, va: angle },
                AcBusSpecification::Pq {
                    p: active,
                    q: -22.0,
                },
            ],
        )
        .unwrap();
        let (dc, _) = ac.to_dc_pf();
        let solution = DcPfSolution::new(
            Arc::new(dc.clone()),
            Termination::Converged,
            vec![0.0, -0.02],
            vec![40.0, -40.0],
            vec![40.0],
            vec![-40.0],
            Vec::new(),
        )
        .unwrap();
        // DC instances have no collection layout in this release.
        let error = powerio::PioTimeSeries::from_values(
            vec![TimePoint::new("one", None).unwrap()],
            vec![PioValue::DcPfInstance(dc.clone())],
        )
        .unwrap_err();
        assert_eq!(
            error.diagnostics()[0].code(),
            "VALIDATE.COLLECTION.ELEMENT_TYPE"
        );
        for value in [PioValue::DcPfInstance(dc), PioValue::DcPfSolution(solution)] {
            let error = serialize(&PioModule::new(value)).unwrap_err();
            assert_eq!(
                error.diagnostics()[0].code(),
                "EMIT.MODULE.SERIALIZE_FAILED"
            );
            assert!(error.to_string().contains("bus specification"), "{error}");
        }
    }
}

#[test]
fn dc_ir_allows_an_explicit_ac_projection_with_the_same_dc_specifications() {
    let ac = AcPfInstance::new(
        network(),
        vec![
            AcBusSpecification::Reference { vm: 1.02, va: 0.0 },
            AcBusSpecification::Pq { p: -40.0, q: -22.0 },
        ],
    )
    .unwrap();
    let (dc, _) = ac.to_dc_pf();
    let text = serialize(&PioModule::new(PioValue::DcPfInstance(dc.clone()))).unwrap();
    let PioValue::DcPfInstance(back) = deserialize(&text).unwrap().into_value() else {
        panic!("DC instance expected")
    };
    assert_eq!(back.specifications(), dc.specifications());
}

#[test]
fn dc_ir_keeps_normalized_ac_projections_with_either_hvdc_treatment() {
    use powerio_tx::HvdcTreatment;
    let mut raw = hvdc_network();
    raw.buses_mut()[0].va = 30.0;
    for (treatment, injection) in [
        (HvdcTreatment::FixedInjection, -30.5),
        (HvdcTreatment::Ignore, -40.0),
    ] {
        let ac =
            AcPfInstance::from_network_with_hvdc(raw.to_normalized().unwrap(), treatment).unwrap();
        let (dc, _) = ac.to_dc_pf();
        let text = round_trip(PioValue::DcPfInstance(dc), "normalized AC projection");
        let PioValue::DcPfInstance(back) = deserialize(&text).unwrap().into_value() else {
            panic!("DC instance expected")
        };
        assert!(back.network().is_normalized());
        assert_eq!(back.hvdc_treatment(), treatment);
        let DcBusSpecification::Reference { va_degrees } = back.specifications()[0] else {
            panic!("reference bus expected")
        };
        assert!((va_degrees - 30.0).abs() < 1e-12);
        assert!((dc_net_active_power(&back, 1) - injection).abs() < 1e-12);
    }
}

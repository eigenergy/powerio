use std::collections::BTreeMap;

use num_complex::Complex64;
use powerio_core::{Destination, EmittedOutput, Fidelity, Source};
use powerio_dist::glm::{PreprocessOptions, emit_canonical, parse};
use powerio_dist::{
    Configuration, DistBus, DistLine, DistLineCode, DistLoad, DistLoadVoltageModel,
    MulticonductorNetwork, VoltageSource,
};

fn network() -> MulticonductorNetwork {
    let mut net = MulticonductorNetwork::new();
    for name in ["source", "sink"] {
        let mut bus = DistBus::new(name, vec!["3".into(), "1".into(), "n".into()]);
        bus.grounded.push("n".into());
        net.buses_mut().push(bus);
    }
    net.sources_mut().push(VoltageSource::new(
        "source",
        "source",
        vec!["3".into(), "1".into()],
        vec![235.0, 240.0],
        vec![2.1, 0.1],
    ));
    net.line_codes_mut().push(DistLineCode::new(
        "code",
        vec![vec![0.0011, 0.0001], vec![0.0001, 0.0012]],
        vec![vec![0.0005, 0.0002], vec![0.0002, 0.0006]],
    ));
    net.lines_mut().push(DistLine::new(
        "line",
        "source",
        "sink",
        vec!["3".into(), "1".into()],
        vec!["3".into(), "1".into()],
        "code",
        1000.0,
    ));
    for (name, model) in [
        (
            "p",
            DistLoadVoltageModel::ConstantPower {
                v_nom: vec![120.0, 240.0],
            },
        ),
        (
            "i",
            DistLoadVoltageModel::ConstantCurrent {
                v_nom: vec![120.0, 240.0],
            },
        ),
        (
            "z",
            DistLoadVoltageModel::ConstantImpedance {
                v_nom: vec![120.0, 240.0],
            },
        ),
    ] {
        let mut load = DistLoad::new(
            name,
            "sink",
            vec!["3".into(), "1".into(), "n".into()],
            Configuration::Wye,
            vec![100.0, 200.0],
            vec![20.0, 50.0],
        );
        load.voltage_model = model;
        net.loads_mut().push(load);
    }
    net
}

fn dss_network(text: &str) -> MulticonductorNetwork {
    let mut no_files = |_: &std::path::Path| {
        Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "no included files in this test",
        ))
    };
    let raw = powerio_dist::dss::__parse_raw_with(text, "case.dss", &mut no_files);
    powerio_dist::dss::to_network_from_raw(&raw).0
}

fn text(net: &MulticonductorNetwork) -> String {
    let emission = emit_canonical(net, Destination::memory("case.glm").unwrap()).unwrap();
    assert_eq!(emission.fidelity(), Fidelity::Canonical);
    let EmittedOutput::Memory { artifacts } = emission.output() else {
        panic!("expected memory output")
    };
    String::from_utf8(artifacts[0].bytes().to_vec()).unwrap()
}

fn reparse(text: &str) -> MulticonductorNetwork {
    parse(
        Source::from_memory("fresh.glm", text.as_bytes()).unwrap(),
        PreprocessOptions::default(),
    )
    .unwrap()
    .into_value()
}

fn laws(net: &MulticonductorNetwork) -> BTreeMap<(String, String, u8), Complex64> {
    let mut result = BTreeMap::new();
    for load in net.loads() {
        let exponent = match load.voltage_model {
            DistLoadVoltageModel::ConstantPower { .. } => 0,
            DistLoadVoltageModel::ConstantCurrent { .. } => 1,
            DistLoadVoltageModel::ConstantImpedance { .. } => 2,
            _ => panic!("unexpected law"),
        };
        for (i, terminal) in load.terminal_map[..load.p_nom.len()].iter().enumerate() {
            let coefficient = Complex64::new(load.p_nom[i], load.q_nom[i])
                / load.voltage_model.v_nom()[i].powi(i32::from(exponent));
            *result
                .entry((load.bus.clone(), terminal.clone(), exponent))
                .or_default() += coefficient;
        }
    }
    result
}

#[test]
fn source_free_output_preserves_phase_order_and_nonuniform_load_voltage_laws() {
    let net = network();
    let restored = reparse(&text(&net));
    let wanted = laws(&net);
    let got = laws(&restored);
    assert_eq!(
        wanted.keys().collect::<Vec<_>>(),
        got.keys().collect::<Vec<_>>()
    );
    for (key, value) in wanted {
        assert!((got[&key] - value).norm() < 1e-12 * value.norm().max(1.0));
    }
    assert_eq!(restored.lines()[0].terminal_map_from, ["1", "3"]);
    let code = &restored.line_codes()[0];
    assert!((code.r_series[0][0] - net.line_codes()[0].r_series[1][1]).abs() < 1e-15);
    assert!((restored.sources()[0].v_magnitude[0] - 240.0).abs() < 1e-12);
    assert!((restored.sources()[0].v_angle[0] - 0.1).abs() < 1e-12);
    assert_eq!(
        restored.loads().iter().map(|l| &l.name).collect::<Vec<_>>(),
        net.loads().iter().map(|l| &l.name).collect::<Vec<_>>()
    );
}

#[test]
fn edits_change_fresh_output_and_zero_laws_keep_their_identity() {
    let mut net = network();
    let before = laws(&reparse(&text(&net)));
    net.loads_mut()[0].p_nom[0] = 0.0;
    net.loads_mut()[0].q_nom[0] = 0.0;
    net.loads_mut()[0].p_nom[1] = 0.0;
    net.loads_mut()[0].q_nom[1] = 0.0;
    let restored = reparse(&text(&net));
    assert_eq!(restored.loads().len(), 3);
    assert_eq!(restored.loads()[0].name, "p");
    let after = laws(&restored);
    assert_ne!(before, after);
    assert_eq!(after[&("sink".into(), "3".into(), 0)], Complex64::default());
}

#[test]
fn grounded_source_reference_is_an_exact_earth_equivalent() {
    let mut net = network();
    let baseline = text(&net);
    net.sources_mut()[0].reference_terminal = Some("n".into());
    assert_eq!(text(&net), baseline);
}

#[test]
fn unrepresented_physics_fails_before_writing_any_artifact() {
    let original = network();
    let mut cases = Vec::new();
    let mut net = original.clone();
    net.line_codes_mut()[0].g_from[0][1] = 0.01;
    cases.push(net);
    let mut net = original.clone();
    net.line_codes_mut()[0].b_from[0][1] = 0.01;
    cases.push(net);
    let mut net = original.clone();
    net.sources_mut()[0].v_magnitude[0] = 0.0;
    cases.push(net);
    let mut net = original.clone();
    net.sources_mut()[0].extras.insert("r1".into(), 0.01.into());
    cases.push(net);
    let mut net = original.clone();
    net.lines_mut()[0].terminal_map_to.reverse();
    cases.push(net);
    let mut net = original.clone();
    net.buses_mut()[0].grounded.clear();
    cases.push(net);
    let mut net = original.clone();
    net.loads_mut()[1].p_nom = vec![1e-200; 2];
    net.loads_mut()[1].q_nom = vec![0.0; 2];
    net.loads_mut()[1].voltage_model = DistLoadVoltageModel::ConstantCurrent {
        v_nom: vec![1e200; 2],
    };
    cases.push(net);
    let mut net = original.clone();
    net.lines_mut()[0].length = f64::MAX;
    cases.push(net);
    for net in cases {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("case.glm");
        assert!(emit_canonical(&net, Destination::path(&path)).is_err());
        assert!(!path.exists());
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
    }
}

#[test]
fn opendss_linecode_source_definition_does_not_block_static_glm_emission() {
    let net = dss_network(
        r"New Circuit.t basekv=13.2 pu=1.0 phases=3 bus1=src.1.2.3.0
New Linecode.lc nphases=4 r1=0.1 x1=0.1 r0=0.3 x0=0.3 units=km
New Line.l1 bus1=src.1.2.3.0 bus2=p1.1.2.3.0 linecode=lc phases=3 length=0.5 units=km
New Load.ld bus1=p1.1.2.3.0 phases=3 kv=7.62 kw=50 kvar=10 model=2
",
    );
    assert!(net.lines().iter().any(|line| line.name == "l1"));
    assert!(net.line_codes().iter().any(|code| {
        code.source
            .as_deref()
            .is_some_and(|source| source.contains("OpenDSS Line."))
    }));
    assert!(
        net.untyped_objects()
            .iter()
            .any(|object| { object.class.eq_ignore_ascii_case("linecode") && object.name == "lc" })
    );

    let output = emit_canonical(&net, Destination::memory("case.glm").unwrap()).unwrap();
    let EmittedOutput::Memory { artifacts } = output.output() else {
        panic!("expected memory output")
    };
    let text = std::str::from_utf8(artifacts[0].bytes()).unwrap();
    assert!(text.contains("l1"));
    assert!(output.diagnostics().iter().any(|diagnostic| {
        diagnostic.code() == "EMIT.GLM.FIELD_DROPPED"
            && format!("{diagnostic:?}").contains("LineCode.lc")
    }));
}

#[test]
fn opendss_solution_options_and_reporting_commands_are_dropped_with_diagnostics() {
    let net = dss_network(
        r"Set DefaultBaseFrequency=50
New Circuit.t basekv=13.2 pu=1.0 phases=3 bus1=src.1.2.3.0
New Line.l1 bus1=src.1.2.3.0 bus2=p1.1.2.3.0 phases=3 r1=0.1 x1=0.1 r0=0.3 x0=0.3 length=0.5 units=km
New Load.ld bus1=p1.1.2.3.0 phases=3 kv=7.62 kw=50 kvar=10 model=2
Set VoltageBases=[13.2]
Set Mode=snapshot
Set ControlMode=OFF
Set tolerance=0.0001 maxiterations=15
Set Frequency=50
Solve
CalcVoltageBases
Show Voltages LN
",
    );
    assert!(net.options().iter().any(|(name, _)| name == "voltagebases"));
    assert!(net.options().iter().any(|(name, _)| name == "mode"));
    assert!(net.options().iter().any(|(name, _)| name == "frequency"));
    assert_eq!(net.base_frequency(), 50.0);
    assert!(net.commands().iter().any(|(verb, _)| verb == "solve"));

    let output = emit_canonical(&net, Destination::memory("case.glm").unwrap()).unwrap();
    let findings = format!("{:?}", output.diagnostics());
    for expected in [
        "voltagebases",
        "mode",
        "frequency",
        "controlmode",
        "tolerance",
        "maxiterations",
        "solve",
        "calcvoltagebases",
        "show",
    ] {
        assert!(
            findings.contains(expected),
            "missing {expected}: {findings}"
        );
    }
    assert!(findings.contains("EMIT.GLM.FIELD_DROPPED"));
}

#[test]
fn opendss_circuit_changing_set_options_remain_blocking() {
    let base = r"New Circuit.t basekv=13.2 pu=1.0 phases=3 bus1=src.1.2.3.0
New Line.l1 bus1=src.1.2.3.0 bus2=p1.1.2.3.0 phases=3 r1=0.1 x1=0.1 r0=0.3 x0=0.3 length=0.5 units=km
New Load.ld bus1=p1.1.2.3.0 phases=3 kv=7.62 kw=50 kvar=10 model=1
";
    for option in [
        "loadmult=0.5",
        "genmult=0.5",
        "loadmodel=admittance",
        "allocationfactors=yes",
        "frequency=50",
        "mode=daily",
        "controlmode=static",
    ] {
        let source = format!("{base}Set {option}\n");
        let net = dss_network(&source);
        let error = emit_canonical(&net, Destination::memory("case.glm").unwrap()).unwrap_err();
        let name = option.split('=').next().unwrap();
        assert!(
            error.to_string().contains(name),
            "Set {option} must block static emission, got: {error}"
        );
    }
}

#[test]
fn opendss_single_phase_and_delta_loads_validate_source_metadata_before_connection_lowering() {
    let single = dss_network(
        r"Set DefaultBaseFrequency=50
New Circuit.t basekv=13.2 pu=1.0 phases=3 bus1=src.1.2.3.0
New Line.l1 bus1=src.1.2.3.0 bus2=p1.1.2.3.0 phases=3 r1=0.1 x1=0.1 r0=0.3 x0=0.3 length=0.5 units=km
New Load.single bus1=p1.1 phases=1 kv=7.2 kw=10 model=2
",
    );
    let single_load = &single.loads()[0];
    assert_eq!(single_load.configuration, Configuration::SinglePhase);
    assert!(matches!(
        single_load.voltage_model,
        DistLoadVoltageModel::ConstantImpedance { .. }
    ));
    let single_error =
        emit_canonical(&single, Destination::memory("single.glm").unwrap()).unwrap_err();
    assert!(
        single_error
            .to_string()
            .contains("phase-pair load has no native explicit connection"),
        "single-phase metadata must pass validation before the independent earth/neutral connection limitation: {single_error}"
    );
    assert!(
        !single_error
            .to_string()
            .contains("uninterpreted electrical extra"),
        "single-phase source metadata must not be rejected as an uninterpreted extra: {single_error}"
    );

    let mut delta = dss_network(
        r"Set DefaultBaseFrequency=50
New Circuit.t basekv=13.2 pu=1.0 phases=3 bus1=src.1.2.3.0
New Line.l1 bus1=src.1.2.3.0 bus2=p1.1.2.3.0 phases=3 r1=0.1 x1=0.1 r0=0.3 x0=0.3 length=0.5 units=km
New Load.delta bus1=p1.1.2.3 phases=3 conn=delta kv=12.47 kw=50 kvar=10 model=2
",
    );
    // Keep one explicit, final, grounded neutral on the bus. The DSS reader
    // names its synthesized neutral numerically; normalize this test fixture
    // to the GLM writer's native neutral token without changing the delta
    // load's three phase-only terminals.
    let delta_bus = delta
        .buses_mut()
        .iter_mut()
        .find(|bus| bus.id == "p1")
        .expect("delta fixture bus p1");
    let neutral = delta_bus
        .grounded
        .first()
        .cloned()
        .expect("one grounded neutral");
    let neutral_position = delta_bus
        .terminals
        .iter()
        .position(|terminal| terminal == &neutral)
        .expect("grounded neutral is mapped on the bus");
    assert_eq!(neutral_position, delta_bus.terminals.len() - 1);
    delta_bus.terminals[neutral_position] = "n".into();
    delta_bus.grounded[0] = "n".into();

    let delta_load = &delta.loads()[0];
    assert_eq!(delta_load.configuration, Configuration::Delta);
    assert!(matches!(
        delta_load.voltage_model,
        DistLoadVoltageModel::ConstantImpedance { .. }
    ));
    let output = emit_canonical(&delta, Destination::memory("delta.glm").unwrap()).unwrap();
    let findings = format!("{:?}", output.diagnostics());
    for expected in [
        "load delta: retained OpenDSS kv metadata",
        "load delta: retained OpenDSS phases metadata",
        "load delta: retained OpenDSS conn metadata",
    ] {
        assert!(
            findings.contains(expected),
            "missing validated delta metadata diagnostic {expected}: {findings}"
        );
    }
}

#[test]
fn opendss_load_model_metadata_must_match_the_typed_voltage_law() {
    let source = r"New Circuit.t basekv=13.2 pu=1.0 phases=3 bus1=src.1.2.3.0
New Line.l1 bus1=src.1.2.3.0 bus2=p1.1.2.3.0 phases=3 r1=0.1 x1=0.1 r0=0.3 x0=0.3 length=0.5 units=km
New Load.ld bus1=p1.1.2.3.0 phases=3 kv=7.62 kw=50 kvar=10 model=2
";
    let mut mismatched = dss_network(source);
    mismatched.loads_mut()[0]
        .extras
        .insert("model".into(), serde_json::json!(5));
    let error = emit_canonical(&mismatched, Destination::memory("case.glm").unwrap()).unwrap_err();
    assert!(error.to_string().contains("model"), "{error}");

    let mut matching = dss_network(&source.replace("model=2", "model=1"));
    matching.loads_mut()[0].voltage_model = DistLoadVoltageModel::ConstantCurrent {
        v_nom: vec![7_620.0 / 3.0_f64.sqrt(); 3],
    };
    matching.loads_mut()[0]
        .extras
        .insert("model".into(), serde_json::json!(5));
    let output = emit_canonical(&matching, Destination::memory("case.glm").unwrap()).unwrap();
    let findings = format!("{:?}", output.diagnostics());
    assert!(
        findings.contains("load ld: retained OpenDSS model metadata"),
        "missing model diagnostic: {findings}"
    );
}

#[test]
fn opendss_bus_with_an_additional_neutral_or_earth_is_rejected() {
    let source = r"New Circuit.t basekv=13.2 pu=1.0 phases=3 bus1=src.1.2.3.0
New Line.l1 bus1=src.1.2.3.0 bus2=p1.1.2.3.0 phases=3 r1=0.1 x1=0.1 r0=0.3 x0=0.3 length=0.5 units=km
New Load.ld bus1=p1.1.2.3.0 phases=3 kv=7.62 kw=50 kvar=10 model=1
";
    for additional_terminal in ["N", "0"] {
        let mut net = dss_network(source);
        let bus = net
            .buses_mut()
            .iter_mut()
            .find(|bus| bus.id == "p1")
            .expect("fixture bus p1");
        let neutral = bus.grounded.first().cloned().expect("one grounded neutral");
        let neutral_position = bus
            .terminals
            .iter()
            .position(|terminal| terminal == &neutral)
            .expect("grounded neutral is in the terminal list");
        assert_eq!(neutral_position, bus.terminals.len() - 1);
        bus.terminals[neutral_position] = "n".into();
        bus.grounded[0] = "n".into();
        bus.terminals
            .insert(neutral_position, additional_terminal.into());

        let error = emit_canonical(&net, Destination::memory("case.glm").unwrap()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("additional neutral/earth terminals"),
            "bus with extra {additional_terminal:?} conductor must block emission: {error}"
        );
    }
}

#[test]
fn opendss_source_metadata_is_dropped_but_unknown_extras_remain_blocking() {
    let source = r"New Circuit.t basekv=13.2 pu=1.0 phases=3 bus1=src.1.2.3.0
New Line.l1 bus1=src.1.2.3.0 bus2=p1.1.2.3.0 phases=3 r1=0.1 x1=0.1 r0=0.3 x0=0.3 length=0.5 units=km
New Load.ld bus1=p1.1.2.3.0 phases=3 kv=7.62 kw=50 kvar=10 model=2
";
    let mut net = dss_network(source);
    for key in ["nominal_phase_kv", "basemva"] {
        assert!(net.sources()[0].extras.contains_key(key), "missing {key}");
    }
    let output = emit_canonical(&net, Destination::memory("case.glm").unwrap()).unwrap();
    let findings = format!("{:?}", output.diagnostics());
    for key in ["nominal_phase_kv", "basemva"] {
        assert!(
            findings.contains(key),
            "missing diagnostic for {key}: {findings}"
        );
    }

    net.sources_mut()[0]
        .extras
        .insert("vendor_voltage_constraint".into(), serde_json::json!(1.05));
    let error = emit_canonical(&net, Destination::memory("case.glm").unwrap()).unwrap_err();
    assert!(
        error.to_string().contains("vendor_voltage_constraint"),
        "{error}"
    );
}

#[test]
fn opendss_load_metadata_is_dropped_only_when_materialized_and_valid() {
    let source = r"New Circuit.t basekv=13.2 pu=1.0 phases=3 bus1=src.1.2.3.0
New Line.l1 bus1=src.1.2.3.0 bus2=p1.1.2.3.0 phases=3 r1=0.1 x1=0.1 r0=0.3 x0=0.3 length=0.5 units=km
New Load.ld bus1=p1.1.2.3.0 phases=3 kv=7.62 kw=50 kvar=10 model=2
";
    let mut net = dss_network(source);
    let output = emit_canonical(&net, Destination::memory("case.glm").unwrap()).unwrap();
    let findings = format!("{:?}", output.diagnostics());
    assert!(findings.contains("load ld: retained OpenDSS kv metadata"));
    assert!(findings.contains("load ld: retained OpenDSS phases metadata"));

    for (key, invalid) in [
        ("kv", serde_json::json!(0.0)),
        ("phases", serde_json::json!(u64::MAX)),
        ("pf", serde_json::json!(0.0)),
        ("model", serde_json::json!(3)),
        ("vendor_voltage_constraint", serde_json::json!(1.05)),
    ] {
        net = dss_network(source);
        net.loads_mut()[0].extras.insert(key.into(), invalid);
        let error = emit_canonical(&net, Destination::memory("case.glm").unwrap()).unwrap_err();
        assert!(
            error.to_string().contains(key),
            "expected {key} to remain blocking: {error}"
        );
    }
}

#[test]
fn opendss_source_metadata_must_be_positive_finite_numbers() {
    let source = r"New Circuit.t basekv=13.2 pu=1.0 phases=3 bus1=src.1.2.3.0
New Line.l1 bus1=src.1.2.3.0 bus2=p1.1.2.3.0 phases=3 r1=0.1 x1=0.1 r0=0.3 x0=0.3 length=0.5 units=km
New Load.ld bus1=p1.1.2.3.0 phases=3 kv=7.62 kw=50 kvar=10 model=1
";
    for key in ["nominal_phase_kv", "basemva"] {
        for (label, invalid) in [
            ("zero", serde_json::json!(0.0)),
            ("negative", serde_json::json!(-1.0)),
            ("nonnumeric", serde_json::Value::Null),
        ] {
            let mut net = dss_network(source);
            net.sources_mut()[0].extras.insert(key.into(), invalid);
            let error = emit_canonical(&net, Destination::memory("case.glm").unwrap()).unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains(&format!("invalid retained OpenDSS {key} metadata")),
                "{label} {key} should be rejected, got: {error}"
            );
        }
    }
}

#[test]
fn opendss_source_units_metadata_requires_a_known_unit_code() {
    let source = r"New Circuit.t basekv=13.2 pu=1.0 phases=3 bus1=src.1.2.3.0
New Line.l1 bus1=src.1.2.3.0 bus2=p1.1.2.3.0 phases=3 r1=0.1 x1=0.1 r0=0.3 x0=0.3 length=0.5 units=km
New Load.ld bus1=p1.1.2.3.0 phases=3 kv=7.62 kw=50 kvar=10 model=1
";
    for (label, invalid) in [
        ("negative", serde_json::json!(-1)),
        ("out_of_range", serde_json::json!(9)),
        ("nonnumeric", serde_json::Value::Null),
    ] {
        let mut net = dss_network(source);
        net.lines_mut()[0]
            .extras
            .insert("dss_source_units".into(), invalid);
        let error = emit_canonical(&net, Destination::memory("case.glm").unwrap()).unwrap_err();
        assert!(
            error.to_string().contains("dss_source_units"),
            "{label} unit code should remain blocking: {error}"
        );
    }
}

#[test]
fn opendss_only_source_metadata_is_not_accepted_for_other_source_formats() {
    let mut net = network();
    net.sources_mut()[0]
        .extras
        .insert("basemva".into(), serde_json::json!(100.0));
    let error = emit_canonical(&net, Destination::memory("case.glm").unwrap()).unwrap_err();
    assert!(
        error.to_string().contains("basemva"),
        "non-OpenDSS source metadata should remain blocking: {error}"
    );
}

#[test]
fn unknown_opendss_commands_remain_blocking_and_name_the_command() {
    let net = dss_network(
        r"New Circuit.t basekv=13.2 pu=1.0 phases=3 bus1=src.1.2.3.0
New Line.l1 bus1=src.1.2.3.0 bus2=p1.1.2.3.0 phases=3 r1=0.1 x1=0.1 r0=0.3 x0=0.3 length=0.5 units=km
New Load.ld bus1=p1.1.2.3.0 phases=3 kv=7.62 kw=50 kvar=10 model=1
VendorRewriteCircuit custom-state
",
    );
    let error = emit_canonical(&net, Destination::memory("case.glm").unwrap()).unwrap_err();
    assert!(
        error.to_string().contains("VendorRewriteCircuit"),
        "{error}"
    );
}

#[test]
fn topology_and_equipment_state_commands_remain_blocking() {
    let base = r"New Circuit.t basekv=13.2 pu=1.0 phases=3 bus1=src.1.2.3.0
New Line.l1 bus1=src.1.2.3.0 bus2=p1.1.2.3.0 phases=3 r1=0.1 x1=0.1 r0=0.3 x0=0.3 length=0.5 units=km
New Load.ld bus1=p1.1.2.3.0 phases=3 kv=7.62 kw=50 kvar=10 model=1
";
    for command in [
        "Open Line.l1 1",
        "Close Line.l1 1",
        "Disable Line.l1",
        "Enable Line.l1",
        "Disable Load.ld",
        "Enable Load.ld",
    ] {
        let source = format!("{base}{command}\n");
        let net = dss_network(&source);
        let verb = command
            .split_whitespace()
            .next()
            .unwrap()
            .to_ascii_lowercase();
        assert!(
            net.commands()
                .iter()
                .any(|(actual, _)| actual.eq_ignore_ascii_case(&verb)),
            "test command was not parsed: {command}"
        );
        let error = emit_canonical(&net, Destination::memory("case.glm").unwrap()).unwrap_err();
        assert!(
            error.to_string().to_ascii_lowercase().contains(&verb),
            "{command} should block static emission, got: {error}"
        );
    }
}

#[test]
fn non_dss_untyped_linecode_is_not_treated_as_a_retained_source_definition() {
    let mut net = network();
    net.untyped_objects_mut()
        .push(powerio_dist::UntypedObject::new(
            "linecode",
            "manual",
            Vec::new(),
        ));
    let error = emit_canonical(&net, Destination::memory("case.glm").unwrap()).unwrap_err();
    assert!(error.to_string().contains("linecode.manual"), "{error}");
}

#[test]
fn non_electrical_projection_losses_are_reported() {
    let mut net = network();
    net.buses_mut()[0].v_max = Some(250.0);
    net.lines_mut()[0].i_max = Some(vec![100.0, 100.0]);
    let result = emit_canonical(&net, Destination::memory("case.glm").unwrap()).unwrap();
    assert_eq!(
        result
            .diagnostics()
            .iter()
            .filter(|d| d.code() == "EMIT.GLM.FIELD_DROPPED")
            .count(),
        2
    );
}

#[test]
fn canonical_numeric_names_declare_native_relaxed_naming_without_changing_ids() {
    let text = "#set relax_naming_rules=1;
module powerflow { solver_method FBS; }
object node { name 1; phases AN; bustype SWING; nominal_voltage 240; }
object load { name 2; parent 1; phases AN; nominal_voltage 240; constant_power_A 100+20j; }";
    let module = powerio_dist::glm::parse(
        Source::from_memory("numbered.glm", text.as_bytes()).unwrap(),
        PreprocessOptions::default(),
    )
    .unwrap();
    let result =
        emit_canonical(module.value(), Destination::memory("numbered.glm").unwrap()).unwrap();
    let EmittedOutput::Memory { artifacts } = result.output() else {
        panic!()
    };
    let fresh = std::str::from_utf8(artifacts[0].bytes()).unwrap();
    assert!(fresh.contains("#set relax_naming_rules=1;"));
    let repeated = powerio_dist::glm::parse(
        Source::from_memory("numbered.glm", fresh.as_bytes()).unwrap(),
        PreprocessOptions::default(),
    )
    .unwrap();
    assert_eq!(repeated.value().buses()[0].id, "1");
    assert_eq!(repeated.value().loads()[0].bus, "1");
}

#[test]
fn fixed_generators_and_inverters_emit_current_signed_injections() {
    use powerio_dist::{DistGenerator, DistIbr, IbrPrimeMover, IbrTopology};
    let mut net = network();
    net.generators_mut().push(DistGenerator::new(
        "gen",
        "sink",
        vec!["3".into(), "1".into(), "n".into()],
        Configuration::Wye,
        vec![1000.0, -300.0],
        vec![200.0, -50.0],
    ));
    let mut inverter = DistIbr::new(
        "pv",
        "sink",
        vec!["3".into(), "1".into()],
        IbrTopology::SinglePhase,
        IbrPrimeMover::Pv,
        vec![2000.0],
    );
    inverter.p_min = Some(vec![500.0]);
    inverter.p_max = inverter.p_min.clone();
    inverter.q_min = Some(vec![-100.0]);
    inverter.q_max = inverter.q_min.clone();
    net.ibrs_mut().push(inverter);
    net.component_locations_mut()
        .push(powerio_dist::DistComponentLocation::new(
            powerio_dist::DistLocationTarget::Generator,
            "gen",
            powerio_dist::DistGeographicPoint::new(Some(0.0), Some(151.0)),
        ));
    net.component_locations_mut()
        .push(powerio_dist::DistComponentLocation::new(
            powerio_dist::DistLocationTarget::Ibr,
            "pv",
            powerio_dist::DistGeographicPoint::new(Some(-27.0), Some(153.0)),
        ));
    let before = serde_json::to_value(&net).unwrap();
    let again = reparse(&text(&net));
    assert!(again.generators().is_empty() && again.ibrs().is_empty());
    for (name, p, q) in [
        ("gen__glm_power_CN", -1000.0_f64, -200.0_f64),
        ("gen__glm_power_AN", 300.0, 50.0),
        ("pv", -500.0, 100.0),
    ] {
        let load = again.loads().iter().find(|l| l.name == name).unwrap();
        assert_eq!(load.p_nom[0].to_bits(), p.to_bits());
        assert_eq!(load.q_nom[0].to_bits(), q.to_bits());
    }
    assert!(again.component_locations().iter().any(|p| p.name == "pv"
        && p.target == powerio_dist::DistLocationTarget::Load
        && p.point.latitude == Some(-27.0)));
    assert!(
        again
            .component_locations()
            .iter()
            .any(|p| p.name.starts_with("gen__") && p.point.latitude == Some(0.0))
    );
    assert_eq!(serde_json::to_value(&net).unwrap(), before);
    net.generators_mut()[0].p_nom[0] = 1500.0;
    let edited = reparse(&text(&net));
    assert_eq!(
        edited
            .loads()
            .iter()
            .find(|l| l.name == "gen__glm_power_CN")
            .unwrap()
            .p_nom[0]
            .to_bits(),
        (-1500.0_f64).to_bits()
    );
}

#[test]
fn inverter_available_power_and_nonfixed_bounds_are_not_dispatch() {
    use powerio_dist::{DistIbr, IbrPrimeMover, IbrTopology};
    let mut net = network();
    let mut inverter = DistIbr::new(
        "pv",
        "sink",
        vec!["1".into(), "n".into()],
        IbrTopology::SinglePhase,
        IbrPrimeMover::Pv,
        vec![2000.0],
    );
    inverter.p_avail = Some(1000.0);
    net.ibrs_mut().push(inverter);
    assert!(emit_canonical(&net, Destination::memory("pv.glm").unwrap()).is_err());
    let i = &mut net.ibrs_mut()[0];
    i.p_min = Some(vec![0.0]);
    i.p_max = Some(vec![1000.0]);
    i.q_min = Some(vec![0.0]);
    i.q_max = Some(vec![0.0]);
    assert!(emit_canonical(&net, Destination::memory("pv.glm").unwrap()).is_err());
}

#[test]
fn zero_admittance_shunt_emits_no_fake_capacitor_rating() {
    let mut net = network();
    net.shunts_mut().push(powerio_dist::DistShunt::new(
        "idle_cap",
        "sink",
        vec!["1".into()],
        vec![vec![0.0]],
        vec![vec![0.0]],
    ));
    net.component_locations_mut()
        .push(powerio_dist::DistComponentLocation::new(
            powerio_dist::DistLocationTarget::Shunt,
            "idle_cap",
            powerio_dist::DistGeographicPoint::new(Some(0.0), Some(151.0)),
        ));
    let before = serde_json::to_value(&net).unwrap();
    let output = emit_canonical(&net, Destination::memory("case.glm").unwrap()).unwrap();
    let EmittedOutput::Memory { artifacts } = output.output() else {
        panic!()
    };
    let content = String::from_utf8(artifacts[0].bytes().to_vec()).unwrap();
    assert!(content.contains("object load { name \"idle_cap\";"));
    assert!(content.contains("constant_power_A 0+0j"));
    assert!(!content.contains("capacitor_A 0"));
    assert!(
        output
            .diagnostics()
            .iter()
            .any(|d| d.code() == "EMIT.GLM.VALUE_REBASED")
    );
    assert_eq!(serde_json::to_value(&net).unwrap(), before);
    let again = reparse(&content);
    assert_eq!(again.shunts().as_slice(), []);
    assert!(again.loads().iter().any(|load| load.name == "idle_cap"));
    assert!(
        again
            .component_locations()
            .iter()
            .any(|p| p.name == "idle_cap"
                && p.target == powerio_dist::DistLocationTarget::Load
                && p.point.latitude == Some(0.0)
                && p.point.longitude == Some(151.0))
    );
}

#[test]
fn canonical_glm_reports_sincal_source_only_losses_on_both_entrypoints() {
    let mut net = network();
    *net.source_format_mut() = Some(powerio_dist::DistSourceFormat::Sincal);
    let output = emit_canonical(&net, Destination::memory("out").unwrap()).unwrap();
    let code = "EMIT.DIST.SINCAL_RETAINED_SOURCE_OMITTED";
    assert_eq!(
        output
            .diagnostics()
            .iter()
            .filter(|d| d.code() == code)
            .count(),
        1
    );
    let text = "module powerflow; object node { name source; phases AN; bustype SWING; nominal_voltage 240; }\n";
    let mut module = parse(
        Source::from_memory("case.glm", text.as_bytes()).unwrap(),
        PreprocessOptions::default(),
    )
    .unwrap();
    *module.value_mut().source_format_mut() = Some(powerio_dist::DistSourceFormat::Sincal);
    for format in [
        powerio_dist::DistTargetFormat::Gridlabd,
        powerio_dist::DistTargetFormat::GridlabdArras,
    ] {
        let output =
            powerio_dist::emit(&module, format, Destination::memory("out").unwrap()).unwrap();
        assert_eq!(
            output
                .diagnostics()
                .iter()
                .filter(|d| d.code() == code)
                .count(),
            1
        );
    }
}

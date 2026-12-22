use powerio_dist::DistLoadVoltageModel;

mod helpers;
use helpers::{
    emit_bmopf_json, emit_dss, emit_pmd_json, parse_bmopf_str, parse_dss_str, parse_pmd_str,
};

fn load_model<'a>(
    net: &'a powerio_dist::MulticonductorNetwork,
    name: &str,
) -> &'a DistLoadVoltageModel {
    &net.loads()
        .iter()
        .find(|l| l.name.eq_ignore_ascii_case(name))
        .unwrap_or_else(|| panic!("missing load {name}"))
        .voltage_model
}

fn all_close(values: &[f64], expected: f64) -> bool {
    values.len() == 3
        && values
            .iter()
            .all(|v| (*v - expected).abs() <= 1e-9 * v.abs().max(expected.abs()).max(1.0))
}

#[test]
fn rich_bmopf_load_voltage_models_preserve_all_variants() {
    let text = r#"{
        "bus": {
            "b1": {"terminal_names": ["1", "2", "3", "4"], "perfectly_grounded_terminals": ["4"]}
        },
        "voltage_source": {
            "source": {
                "bus": "b1", "terminal_map": ["1", "2", "3", "4"],
                "v_magnitude": [7200.0, 7200.0, 7200.0, 0.0],
                "v_angle": [0.0, -120.0, 120.0, 0.0]
            }
        },
        "load": {
            "cp": {
                "bus": "b1", "terminal_map": ["1", "2", "3", "4"],
                "configuration": "WYE", "p_nom": [1.0, 1.0, 1.0], "q_nom": [0.1, 0.1, 0.1],
                "model": "CONSTANT_POWER", "v_nom": [7200.0, 7200.0, 7200.0]
            },
            "ci": {
                "bus": "b1", "terminal_map": ["1", "2", "3", "4"],
                "configuration": "WYE", "p_nom": [1.0, 1.0, 1.0], "q_nom": [0.1, 0.1, 0.1],
                "model": "CONSTANT_CURRENT", "v_nom": [7200.0, 7200.0, 7200.0]
            },
            "cz": {
                "bus": "b1", "terminal_map": ["1", "2", "3", "4"],
                "configuration": "WYE", "p_nom": [1.0, 1.0, 1.0], "q_nom": [0.1, 0.1, 0.1],
                "model": "CONSTANT_IMPEDANCE", "v_nom": [7200.0, 7200.0, 7200.0]
            },
            "zip": {
                "bus": "b1", "terminal_map": ["1", "2", "3", "4"],
                "configuration": "WYE", "p_nom": [1.0, 2.0, 3.0], "q_nom": [0.1, 0.2, 0.3],
                "model": "ZIP", "v_nom": [7200.0, 7200.0, 7200.0],
                "alpha_z": [0.2, 0.2, 0.2], "alpha_i": [0.3, 0.3, 0.3], "alpha_p": [0.5, 0.5, 0.5],
                "beta_z": [0.1, 0.1, 0.1], "beta_i": [0.4, 0.4, 0.4], "beta_p": [0.5, 0.5, 0.5]
            },
            "exp": {
                "bus": "b1", "terminal_map": ["1", "2", "3", "4"],
                "configuration": "WYE", "p_nom": [1.0, 1.0, 1.0], "q_nom": [0.0, 0.0, 0.0],
                "model": "EXPONENTIAL", "v_nom": [7200.0, 7200.0, 7200.0],
                "gamma_p": [1.2, 1.3, 1.4], "gamma_q": [2.1, 2.2, 2.3]
            }
        }
    }"#;
    let net = parse_bmopf_str(text).unwrap();
    assert!(matches!(
        load_model(&net, "cp"),
        DistLoadVoltageModel::ConstantPower { v_nom } if v_nom == &vec![7200.0, 7200.0, 7200.0]
    ));
    assert!(matches!(
        load_model(&net, "ci"),
        DistLoadVoltageModel::ConstantCurrent { v_nom } if v_nom == &vec![7200.0, 7200.0, 7200.0]
    ));
    assert!(matches!(
        load_model(&net, "cz"),
        DistLoadVoltageModel::ConstantImpedance { v_nom } if v_nom == &vec![7200.0, 7200.0, 7200.0]
    ));
    assert!(matches!(
        load_model(&net, "zip"),
        DistLoadVoltageModel::Zip { alpha_i, beta_z, .. }
            if alpha_i == &vec![0.3, 0.3, 0.3] && beta_z == &vec![0.1, 0.1, 0.1]
    ));
    assert!(matches!(
        load_model(&net, "exp"),
        DistLoadVoltageModel::Exponential { gamma_p, gamma_q, .. }
            if gamma_p == &vec![1.2, 1.3, 1.4] && gamma_q == &vec![2.1, 2.2, 2.3]
    ));

    let out = emit_bmopf_json(&net);
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    let back = parse_bmopf_str(&out.text).unwrap();
    assert_eq!(net.loads(), back.loads());
    let doc: serde_json::Value = serde_json::from_str(&out.text).unwrap();
    assert_eq!(
        doc["load"]["exp"]["gamma_p"],
        serde_json::json!([1.2, 1.3, 1.4])
    );
    assert_eq!(
        doc["load"]["zip"]["alpha_p"],
        serde_json::json!([0.5, 0.5, 0.5])
    );
    assert_eq!(
        doc["load"]["cp"]["v_nom"],
        serde_json::json!([7200.0, 7200.0, 7200.0])
    );
}

#[test]
fn rich_pmd_load_voltage_models_keep_model_and_nominal_voltage() {
    let text = r#"{
        "data_model": "ENGINEERING",
        "bus": {"b1": {"terminals": [1, 2, 3, 4], "grounded": [4], "status": "ENABLED"}},
        "load": {
            "ci": {
                "bus": "b1", "connections": [1, 2, 3, 4], "configuration": "WYE",
                "pd_nom": [1.0, 1.0, 1.0], "qd_nom": [0.1, 0.1, 0.1],
                "model": "CURRENT", "vm_nom": [7.2, 7.2, 7.2], "status": "ENABLED"
            },
            "cz": {
                "bus": "b1", "connections": [1, 2, 3, 4], "configuration": "WYE",
                "pd_nom": [1.0, 1.0, 1.0], "qd_nom": [0.1, 0.1, 0.1],
                "model": "IMPEDANCE", "vm_nom": [7.2, 7.2, 7.2], "status": "ENABLED"
            },
            "zip": {
                "bus": "b1", "connections": [1, 2, 3, 4], "configuration": "WYE",
                "pd_nom": [1.0, 1.0, 1.0], "qd_nom": [0.1, 0.1, 0.1],
                "model": "ZIPV", "vm_nom": [7.2, 7.2, 7.2], "status": "ENABLED"
            }
        }
    }"#;
    let net = parse_pmd_str(text).unwrap();
    assert!(matches!(
        load_model(&net, "ci"),
        DistLoadVoltageModel::ConstantCurrent { v_nom } if v_nom == &vec![7200.0, 7200.0, 7200.0]
    ));
    assert!(matches!(
        load_model(&net, "cz"),
        DistLoadVoltageModel::ConstantImpedance { v_nom } if v_nom == &vec![7200.0, 7200.0, 7200.0]
    ));
    assert!(matches!(
        load_model(&net, "zip"),
        DistLoadVoltageModel::Zip { v_nom, .. } if v_nom == &vec![7200.0, 7200.0, 7200.0]
    ));

    let out = emit_pmd_json(&net);
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    let doc: serde_json::Value = serde_json::from_str(&out.text).unwrap();
    assert_eq!(
        doc["load"]["ci"]["vm_nom"],
        serde_json::json!([7.2, 7.2, 7.2])
    );
    let back = parse_pmd_str(&out.text).unwrap();
    assert_eq!(load_model(&back, "ci"), load_model(&net, "ci"));
    assert_eq!(load_model(&back, "cz"), load_model(&net, "cz"));
    assert_eq!(load_model(&back, "zip"), load_model(&net, "zip"));
}

#[test]
fn rich_opendss_load_models_and_switches_round_trip() {
    let dss = "New Circuit.rich basekv=12.47\n\
        New LineCode.lc nphases=3 r1=0.1 x1=0.2 c1=3.0 units=km normamps=400\n\
        New Line.sw bus1=sourcebus.1.2.3 bus2=b2.1.2.3 phases=3 switch=y\n\
        New SwtControl.swctrl switchedobj=Line.sw action=open\n\
        New Load.ci bus1=b2.1.2.3 phases=3 conn=wye kv=12.47 kw=90 kvar=45 model=5\n\
        New Load.cz bus1=b2.1.2.3 phases=3 conn=wye kv=12.47 kw=90 kvar=45 model=2\n\
        New Load.cp3 bus1=b2.1.2.3 phases=3 conn=wye kv=12.47 kw=90 kvar=45 model=3\n\
        New Load.zip bus1=b2.1.2.3 phases=3 conn=wye kv=12.47 kw=90 kvar=45 model=8 zipv=[0.2,0.3,0.5,0.1,0.4,0.5,0.8]\n";
    let net = parse_dss_str(dss);
    assert_eq!(net.switches().as_slice(), []);
    assert!(
        net.diagnostics
            .iter()
            .any(|d| d.code() == "READ.DSS.RETAINED_SOURCE_ONLY")
    );
    let switch_line = net.lines().iter().find(|l| l.name == "sw").unwrap();
    let switch_code = net.linecode(&switch_line.linecode).unwrap();
    assert_eq!(switch_line.bus_from, "sourcebus");
    assert_eq!(switch_line.bus_to, "b2");
    // With active controls excluded, Action=open does not execute. The
    // native switch=yes defaults leave a closed 0.001 + j0.001 ohm line.
    for i in 0..3 {
        for j in 0..3 {
            let expected = if i == j { 0.001 } else { 0.0 };
            assert!((switch_code.r_series[i][j] * switch_line.length - expected).abs() < 1e-15);
            assert!((switch_code.x_series[i][j] * switch_line.length - expected).abs() < 1e-15);
        }
    }
    let assert_switch_impedance = |other: &powerio_dist::MulticonductorNetwork| {
        let line = other.lines().iter().find(|l| l.name == "sw").unwrap();
        let code = other.linecode(&line.linecode).unwrap();
        assert_eq!(line.bus_from, switch_line.bus_from);
        assert_eq!(line.bus_to, switch_line.bus_to);
        assert_eq!(line.terminal_map_from, switch_line.terminal_map_from);
        assert_eq!(line.terminal_map_to, switch_line.terminal_map_to);
        for i in 0..3 {
            for j in 0..3 {
                assert!(
                    (code.r_series[i][j] * line.length
                        - switch_code.r_series[i][j] * switch_line.length)
                        .abs()
                        < 1e-15
                );
                assert!(
                    (code.x_series[i][j] * line.length
                        - switch_code.x_series[i][j] * switch_line.length)
                        .abs()
                        < 1e-15
                );
            }
        }
    };
    let dss_v_nom = 12_470.0 / 3f64.sqrt();
    assert!(matches!(
        load_model(&net, "ci"),
        DistLoadVoltageModel::BoundedZip { v_nom, alpha_i, .. } if all_close(v_nom, dss_v_nom) && alpha_i == &vec![1.0; 3]
    ));
    assert!(matches!(
        load_model(&net, "cz"),
        DistLoadVoltageModel::ConstantImpedance { v_nom } if all_close(v_nom, dss_v_nom)
    ));
    assert!(matches!(
        load_model(&net, "zip"),
        DistLoadVoltageModel::BoundedZip { alpha_z, beta_i, .. }
            if alpha_z == &vec![0.2, 0.2, 0.2] && beta_i == &vec![0.4, 0.4, 0.4]
    ));
    let dss_direct = emit_dss(&net);
    assert!(
        dss_direct
            .text
            .contains("zipv=(0.2, 0.3, 0.5, 0.1, 0.4, 0.5, 0.8)"),
        "{}",
        dss_direct.text
    );
    let canonical = parse_dss_str(&dss_direct.text);
    assert_eq!(load_model(&canonical, "cp3"), load_model(&net, "cp3"));
    assert!(matches!(load_model(&canonical, "cp3"),
        DistLoadVoltageModel::BoundedExponential { gamma_p, gamma_q, .. }
        if all_close(gamma_p, 0.0) && all_close(gamma_q, 2.0)
    ));

    assert_nominal_json_projection(&net, dss_v_nom, assert_switch_impedance);
}

#[allow(clippy::float_cmp)] // The nominal coefficients and input voltage are identical.
fn assert_nominal_json_projection(
    net: &powerio_dist::MulticonductorNetwork,
    dss_v_nom: f64,
    assert_switch_impedance: impl Fn(&powerio_dist::MulticonductorNetwork),
) {
    let bmopf = emit_bmopf_json(net);
    let bmopf_doc: serde_json::Value = serde_json::from_str(&bmopf.text).unwrap();
    assert_eq!(bmopf_doc["load"]["ci"]["model"], "CONSTANT_CURRENT");
    assert_eq!(bmopf_doc["load"]["cz"]["model"], "CONSTANT_IMPEDANCE");
    assert_eq!(bmopf_doc["load"]["zip"]["model"], "ZIP");
    assert_eq!(
        bmopf_doc["load"]["zip"]["alpha_z"],
        serde_json::json!([0.2, 0.2, 0.2])
    );
    assert!(bmopf_doc["line"].get("sw").is_some());
    let from_bmopf = parse_bmopf_str(&bmopf.text).unwrap();
    assert_switch_impedance(&from_bmopf);
    assert!(matches!(
        load_model(&from_bmopf, "zip"),
        DistLoadVoltageModel::Zip { .. }
    ));
    assert_eq!(bmopf_doc["load"]["cp3"]["model"], "EXPONENTIAL");
    assert_eq!(
        bmopf_doc["load"]["cp3"]["gamma_p"],
        serde_json::json!([0., 0., 0.])
    );
    assert_eq!(
        bmopf_doc["load"]["cp3"]["gamma_q"],
        serde_json::json!([2., 2., 2.])
    );
    for name in ["ci", "zip", "cp3"] {
        assert!(bmopf.warnings.iter().any(
            |w| w.contains(&format!("load {name}:")) && w.contains("voltage-band transitions")
        ));
        assert_eq!(
            load_model(&from_bmopf, name)
                .power_scale(0, dss_v_nom)
                .unwrap(),
            load_model(net, name).power_scale(0, dss_v_nom).unwrap()
        );
    }

    let dss_back = emit_dss(&from_bmopf);
    assert!(
        dss_back
            .warnings
            .iter()
            .any(|w| w.contains("load cp3:") && w.contains("outside the nominal voltage interval"))
    );
    let reparsed = parse_dss_str(&dss_back.text);
    assert_switch_impedance(&reparsed);
    // JSON retains the nominal law, not the original voltage window. The
    // canonical DSS writer supplies its documented default window.
    assert!(matches!(
        load_model(&reparsed, "ci"),
        DistLoadVoltageModel::BoundedZip {
            v_min_pu: 0.0,
            v_max_pu: 2.0,
            ..
        }
    ));
    let cp3 = load_model(&reparsed, "cp3");
    assert_eq!(
        &cp3.without_voltage_bounds(),
        load_model(&from_bmopf, "cp3")
    );
    for phase in 0..3 {
        let [p, q] = cp3.power_scale(phase, 0.75 * dss_v_nom).unwrap();
        assert!((p - 1.0).abs() < 1e-14);
        assert!((q - 0.75_f64.powi(2)).abs() < 1e-14);
    }
    assert_eq!(load_model(&reparsed, "cz"), load_model(net, "cz"));
    assert_eq!(
        load_model(&reparsed, "zip")
            .power_scale(0, dss_v_nom)
            .unwrap(),
        load_model(net, "zip").power_scale(0, dss_v_nom).unwrap()
    );
}

mod helpers;
use powerio_tx::{BusId, StaticVarCompensator, TargetFormat};
use serde_json::{Value, json};
fn source() -> Value {
    json!({"network":{
     "caseid":{"fields":["rev","sbase","basfrq","title1"],"data":[35,100,60,"review"]},
     "bus":{"fields":["ibus","name","baskv","ide","vm","va"],"data":[[1,"HV",230,3,1,0],[2,"LV",115,1,1,0]]},
     "load":{"fields":["ibus","loadid","pl","ql","stat"],"data":[[2,"L1",0,0,1]]},
     "facts":{"fields":["name","ibus","jbus","mode","vset","shmx","fcreg","nreg"],"data":[["F1",1,0,1,1.02,100,2,1]]},
     "sub":{"fields":["isub","name","lati","long","srg"],"data":[[1,"SUB",0,0,0]]},
     "subnode":{"fields":["isub","inode","name","ibus","stat","vm","va"],"data":[[1,1,"REMOTE",2,1,1,0],[1,2,"LOCAL",1,1,1,0]]},
     "subterm":{"fields":["isub","inode","type","eqid","ibus","jbus","kbus"],"data":[[1,1,"L","L1",2,0,0],[1,2,"A","F1",1,0,0]]}
    }})
}
fn parse(s: &Value) -> helpers::Parsed {
    helpers::parse_str(&s.to_string(), "rawx").unwrap()
}
fn field(root: &Value, table: &str, row: usize, key: &str) -> Value {
    let t = &root["network"][table];
    let at = t["fields"]
        .as_array()
        .unwrap()
        .iter()
        .position(|v| v == key)
        .unwrap();
    t["data"][row][at].clone()
}
#[test]
fn remote_vset_is_on_the_regulated_voltage_base_on_read() {
    let raw = "0,100,35,0,1,60 / synthetic
CASE
COMMENT
0 / END OF SYSTEM-WIDE DATA, BEGIN BUS DATA
1,'HV',230,3,1,1,1,1,0
2,'LV',115,1,1,1,1,1,0
0 / END OF BUS DATA, BEGIN LOAD DATA
2,'L1',1,1,1,0,0
0 / END OF LOAD DATA, BEGIN FACTS DEVICE DATA
'F1',1,0,1,0,0,1.02,100,9999,0.9,1.1,1,0,0.05,100,1,0,0,0,2,1,''
0 / END OF FACTS DEVICE DATA, BEGIN SUBSTATION DATA
1,'SUB',0,0,0
1,'REMOTE',2,1,1,0
0 / END OF SUBSTATION NODE DATA
0 / END OF SUBSTATION SWITCHING DEVICE DATA
2,1,'L','L1'
0 / END OF SUBSTATION EQUIPMENT TERMINAL DATA
0 / END OF SUBSTATION DATA
Q
";
    let p = helpers::parse_str(raw, "psse").unwrap();
    let svc = &p.network.static_var_compensators()[0];
    assert!(svc.regulating_terminal.is_some());
    assert!(
        (svc.voltage_setpoint_kv - 117.3).abs() < 1e-10,
        "remote 115 kV setpoint must be 1.02*115, got {}",
        svc.voltage_setpoint_kv
    );
}
#[test]
fn remote_vset_is_on_the_regulated_voltage_base_on_write() {
    let mut p = parse(&source());
    let t = &p
        .network
        .detailed_connectivity()
        .as_ref()
        .unwrap()
        .terminals[0];
    let reference = serde_json::from_value::<powerio_tx::TerminalReference>(
        json!({"equipment":t.equipment,"terminal":t.terminal}),
    )
    .unwrap();
    p.network.static_var_compensators_mut()[0].regulating_terminal = Some(reference);
    p.network.static_var_compensators_mut()[0].voltage_setpoint_kv = 117.3;
    let out = helpers::emit_value(&p.network, TargetFormat::PsseRawx).unwrap();
    let root: Value = serde_json::from_str(&out.text).unwrap();
    assert_eq!(field(&root, "facts", 0, "fcreg"), json!(2));
    assert!(
        (field(&root, "facts", 0, "vset").as_f64().unwrap() - 1.02).abs() < 1e-10,
        "writer uses local rather than regulated bus base: {}",
        field(&root, "facts", 0, "vset")
    );
}
#[test]
fn facts_terminal_is_attached_to_the_typed_compensator() {
    let p = parse(&source());
    let svc = &p.network.static_var_compensators()[0];
    let detailed = p.network.detailed_connectivity().as_ref().unwrap();
    assert!(
        detailed
            .terminals
            .iter()
            .any(|t| t.equipment.component_type() == "static_var_compensator"
                && Some(t.equipment.local_id()) == svc.uid.as_deref()),
        "FACTS terminal remains an unrelated generic equipment identity"
    );
}
#[test]
fn generated_names_do_not_collide_with_retained_facts_names() {
    let mut s = source();
    s["network"]["facts"]["data"][0][0] = json!("SVC2");
    s["network"].as_object_mut().unwrap().remove("subterm");
    let mut p = parse(&s);
    let mut svc = StaticVarCompensator::new(BusId(2), -0.001, 0.001);
    svc.regulating = true;
    svc.voltage_setpoint_kv = 115.0;
    p.network.static_var_compensators_mut().push(svc);
    let out = helpers::emit_value(&p.network, TargetFormat::PsseRawx).unwrap();
    let root: Value = serde_json::from_str(&out.text).unwrap();
    let a = field(&root, "facts", 0, "name");
    let b = field(&root, "facts", 1, "name");
    assert_ne!(a, b, "writer emitted duplicate FACTS names");
}
#[test]
fn current_limit_projection_has_a_runtime_fidelity_diagnostic() {
    let mut s = source();
    s["network"]["facts"]["data"][0][6] = json!(0);
    s["network"]["facts"]["data"][0][7] = json!(0);
    for key in ["sub", "subnode", "subterm"] {
        s["network"].as_object_mut().unwrap().remove(key);
    }
    let p = parse(&s);
    let svc = &p.network.static_var_compensators()[0];
    let bound = svc.b_max_siemens * (230.0_f64 * 0.95).powi(2);
    assert!((bound - 90.25).abs() < 1e-10);
    assert!(
        p.render_diagnostics()
            .iter()
            .any(|w| w.to_ascii_lowercase().contains("current")
                && w.to_ascii_lowercase().contains("susceptance")),
        "STATCOM current limit projected to fixed B without a fidelity diagnostic"
    );
}
#[test]
fn local_facts_limits_status_and_rawx_roundtrip_control() {
    let mut s = source();
    s["network"]["facts"]["data"][0][6] = json!(0);
    s["network"]["facts"]["data"][0][7] = json!(0);
    s["network"]["facts"]["data"][0][3] = json!(0);
    for key in ["sub", "subnode", "subterm"] {
        s["network"].as_object_mut().unwrap().remove(key);
    }
    let p = parse(&s);
    let svc = &p.network.static_var_compensators()[0];
    assert!(!svc.in_service);
    assert!((svc.voltage_setpoint_kv - 234.6).abs() < 1e-10);
    assert!((svc.b_max_siemens - 100.0 / 230.0_f64.powi(2)).abs() < 1e-15);
    let out = helpers::emit_value(&p.network, TargetFormat::PsseRawx).unwrap();
    let back = helpers::parse_str(&out.text, "rawx").unwrap();
    assert_eq!(
        p.network.static_var_compensators(),
        back.network.static_var_compensators()
    );
}

#[test]
fn rawx_facts_nreg_is_resolved_and_roundtrips() {
    let mut s = source();
    s["network"]["subterm"]["data"]
        .as_array_mut()
        .unwrap()
        .truncate(1);
    let p = parse(&s);
    let svc = &p.network.static_var_compensators()[0];
    let out = helpers::emit_value(&p.network, TargetFormat::PsseRawx).unwrap();
    let root: Value = serde_json::from_str(&out.text).unwrap();
    assert!(
        svc.regulating_terminal.is_some(),
        "valid FACTS NREG ignored without a diagnostic"
    );
    assert_eq!(field(&root, "facts", 0, "nreg"), json!(1));
}

#[test]
fn remote_regulation_survives_raw_revisions_and_serde() {
    let parsed = parse(&source());
    let network = helpers::serde_round_trip(&parsed.network);
    for revision in [33, 34, 35] {
        let out = helpers::emit_psse_rev(&network, revision);
        let back = helpers::parse_str(&out.text, "psse").unwrap();
        let svc = &back.network.static_var_compensators()[0];
        assert!((svc.voltage_setpoint_kv - 117.3).abs() < 1e-10);
        assert!((svc.b_max_siemens - 100.0 / 230.0_f64.powi(2)).abs() < 1e-15);
        assert_eq!(svc.regulating_terminal.is_some(), revision >= 34);
        if revision == 33 {
            assert!(
                out.render_diagnostics()
                    .iter()
                    .any(|line| line.contains("NREG"))
            );
        } else {
            let rawx = helpers::emit_value(&back.network, TargetFormat::PsseRawx).unwrap();
            let root: Value = serde_json::from_str(&rawx.text).unwrap();
            assert_eq!(field(&root, "facts", 0, "nreg"), json!(1));
            assert_eq!(field(&root, "facts", 0, "fcreg"), json!(2));
        }
    }
}

#[test]
fn missing_regulating_nodes_are_diagnosed_in_raw_and_rawx() {
    let mut source = source();
    source["network"]["facts"]["data"][0][7] = json!(99);
    let parsed = parse(&source);
    assert!(
        parsed.network.static_var_compensators()[0]
            .regulating_terminal
            .is_none()
    );
    assert!(
        parsed
            .render_diagnostics()
            .iter()
            .any(|line| line.contains("REFERENCE_DROPPED") && line.contains("99"))
    );
    let raw = helpers::emit_psse_rev(&parse(&self::source()).network, 35).text;
    let raw = raw.replace(", 2, 1, ''", ", 2, 99, ''");
    let back = helpers::parse_str(&raw, "psse").unwrap();
    assert!(
        back.network.static_var_compensators()[0]
            .regulating_terminal
            .is_none()
    );
    assert!(
        back.render_diagnostics()
            .iter()
            .any(|line| line.contains("REFERENCE_DROPPED") && line.contains("99"))
    );
}

#[test]
fn series_facts_do_not_shift_shunt_terminal_or_regulation_mapping() {
    let mut source = source();
    source["network"]["facts"]["data"]
        .as_array_mut()
        .unwrap()
        .insert(0, json!(["SERIES", 1, 2, 1, 1.0, 50, 0, 0]));
    let parsed = parse(&source);
    assert_eq!(parsed.network.static_var_compensators().len(), 1);
    let svc = &parsed.network.static_var_compensators()[0];
    assert!(svc.regulating_terminal.is_some());
    assert_eq!(svc.extras["psse_name"], "F1");
    assert!(
        parsed
            .network
            .detailed_connectivity()
            .as_ref()
            .unwrap()
            .terminals
            .iter()
            .any(|terminal| terminal.equipment.component_type() == "static_var_compensator")
    );
    assert!(
        parsed
            .render_diagnostics()
            .iter()
            .any(|line| line.contains("series device"))
    );
}

#[test]
fn retained_names_are_reserved_before_any_generated_name() {
    let mut network = parse(&source()).network;
    network.static_var_compensators_mut()[0]
        .extras
        .remove("psse_name");
    let mut retained = StaticVarCompensator::new(BusId(2), -0.001, 0.001);
    retained.voltage_setpoint_kv = 115.0;
    retained.extras.insert("psse_name".into(), json!("SVC1"));
    network.static_var_compensators_mut().push(retained);
    let emitted = helpers::emit_value(&network, TargetFormat::PsseRawx).unwrap();
    let root: Value = serde_json::from_str(&emitted.text).unwrap();
    assert_ne!(field(&root, "facts", 0, "name"), json!("SVC1"));
    assert_eq!(field(&root, "facts", 1, "name"), json!("SVC1"));
}

#[test]
fn sanitized_collisions_keep_detailed_terminals_bound_to_unique_devices() {
    let mut source = source();
    source["network"]["facts"]["data"]
        .as_array_mut()
        .unwrap()
        .push(json!(["F2", 1, 0, 1, 1.0, 50, 0, 0]));
    source["network"]["subterm"]["data"]
        .as_array_mut()
        .unwrap()
        .push(json!([1, 2, "A", "F2", 1, 0, 0]));
    let mut network = parse(&source).network;
    network.static_var_compensators_mut()[0]
        .extras
        .insert("psse_name".into(), json!("D/EV"));
    network.static_var_compensators_mut()[1]
        .extras
        .insert("psse_name".into(), json!("D'EV"));
    for target in [
        TargetFormat::Psse { rev: 34 },
        TargetFormat::Psse { rev: 35 },
        TargetFormat::PsseRawx,
    ] {
        let out = helpers::emit_value(&network, target).unwrap();
        let format = if matches!(target, TargetFormat::PsseRawx) {
            "rawx"
        } else {
            "psse"
        };
        let back = helpers::parse_str(&out.text, format).unwrap();
        let svcs = back.network.static_var_compensators();
        assert_ne!(svcs[0].extras["psse_name"], svcs[1].extras["psse_name"]);
        let detailed = back.network.detailed_connectivity().as_ref().unwrap();
        for svc in svcs {
            assert_eq!(
                detailed
                    .terminals
                    .iter()
                    .filter(|terminal| terminal.equipment.component_type()
                        == "static_var_compensator"
                        && Some(terminal.equipment.local_id()) == svc.uid.as_deref())
                    .count(),
                1
            );
        }
        assert!(
            out.render_diagnostics()
                .iter()
                .any(|line| line.contains("collided"))
        );
    }
}

#[test]
fn current_and_susceptance_limits_match_only_at_unity_with_diagnostics_both_ways() {
    let parsed = parse(&source());
    let svc = &parsed.network.static_var_compensators()[0];
    for voltage in [0.95_f64, 1.0, 1.05] {
        let fixed_b_limit = svc.b_max_siemens * (230.0 * voltage).powi(2);
        let current_limit = 100.0 * voltage;
        assert!((fixed_b_limit / current_limit - voltage).abs() < 1e-12);
    }
    assert!(
        parsed
            .render_diagnostics()
            .iter()
            .any(|line| line.contains("current limit") && line.contains("susceptance"))
    );
    for target in [TargetFormat::Psse { rev: 33 }, TargetFormat::PsseRawx] {
        let emitted = helpers::emit_value(&parsed.network, target).unwrap();
        assert!(
            emitted
                .render_diagnostics()
                .iter()
                .any(|line| line.contains("current limit") && line.contains("susceptance"))
        );
    }
    let mut zero = source();
    zero["network"]["facts"]["data"][0][5] = json!(0);
    let parsed = parse(&zero);
    assert!(
        parsed.network.static_var_compensators()[0]
            .b_max_siemens
            .abs()
            < f64::EPSILON
    );
    assert!(
        !parsed
            .render_diagnostics()
            .iter()
            .any(|line| line.contains("current limit"))
    );
}

#[test]
fn retained_rawx_bytes_stay_exact_despite_typed_projection_diagnostics() {
    let source = serde_json::to_string_pretty(&source()).unwrap();
    let parsed = helpers::parse_str(&source, "rawx").unwrap();
    let emitted = helpers::emit_module(&parsed.module, TargetFormat::PsseRawx).unwrap();
    assert_eq!(emitted.text, source);
}

#[test]
fn facts_shunt_without_substation_data_rereads_from_xiidm() {
    let raw = "0,100,35,0,1,60 / synthetic
CASE
COMMENT
0 / END OF SYSTEM-WIDE DATA, BEGIN BUS DATA
1,'HV',230,3,1,1,1,1,0
2,'LV',115,1,1,1,1,1,0
0 / END OF BUS DATA, BEGIN FACTS DEVICE DATA
'F1',1,0,1,0,0,1.02,100,9999,0.9,1.1,1,0,0.05,100,1,0,0,0,0,0,''
0 / END OF FACTS DEVICE DATA
Q
";
    let p = helpers::parse_str(raw, "psse").unwrap();
    let out = helpers::emit_value(&p.network, TargetFormat::Xiidm).unwrap();
    let svc = out
        .text
        .lines()
        .find(|line| line.contains("<iidm:staticVarCompensator "))
        .unwrap();
    assert!(svc.contains(" bus=\"B1\""), "SVC has no terminal: {svc}");
    assert!(
        svc.contains(" connectableBus=\"B1\""),
        "SVC has no terminal: {svc}"
    );
    let back = helpers::parse_str(&out.text, "xiidm").unwrap();
    let svcs = back.network.static_var_compensators();
    assert_eq!(svcs.len(), 1);
    assert_eq!(svcs[0].bus, BusId(1));
}

#[test]
fn svc_without_uid_gets_a_derived_xiidm_terminal() {
    let mut network = parse(&source()).network;
    *network.detailed_connectivity_mut() = None;
    network.static_var_compensators_mut()[0].uid = None;
    let out = helpers::emit_value(&network, TargetFormat::Xiidm).unwrap();
    let back = helpers::parse_str(&out.text, "xiidm").unwrap();
    assert_eq!(back.network.static_var_compensators()[0].bus, BusId(1));
}

/// Substation data that names the terminal of load `L1` alone: load `L2` and
/// FACTS device `F1` at the same bus have no stated terminal.
const PARTIAL_SUBSTATION_DATA: &str = "0,100,35,0,1,60 / synthetic
CASE
COMMENT
0 / END OF SYSTEM-WIDE DATA, BEGIN BUS DATA
1,'HV',115,3,1,1,1,1,0
2,'LV',115,1,1,1,1,1,0
0 / END OF BUS DATA, BEGIN LOAD DATA
2,'L1',1,1,1,0,0
2,'L2',1,1,1,0,0
0 / END OF LOAD DATA, BEGIN FIXED SHUNT DATA
0 / END OF FIXED SHUNT DATA, BEGIN GENERATOR DATA
1,'1',10,0,10,-10,1,0,100
0 / END OF GENERATOR DATA, BEGIN BRANCH DATA
1,2,'1',0.01,0.1,0,0,0,0,0,0,0,1,1,0,1
0 / END OF BRANCH DATA, BEGIN FACTS DEVICE DATA
'F1',2,0,1,0,0,1.02,100,9999,0.9,1.1,1,0,0.05,100,1,0,0,0,0,0,''
0 / END OF FACTS DEVICE DATA, BEGIN SUBSTATION DATA
1,'SUB',0,0,0
1,'N1',2,1,1,0
0 / END OF SUBSTATION NODE DATA
0 / END OF SUBSTATION SWITCHING DEVICE DATA
2,1,'L','L1'
0 / END OF SUBSTATION EQUIPMENT TERMINAL DATA
0 / END OF SUBSTATION DATA
Q
";

fn xiidm_element<'a>(text: &'a str, element: &str, id: &str) -> &'a str {
    text.lines()
        .find(|line| line.contains(&format!("<iidm:{element} id=\"{id}\"")))
        .unwrap_or_else(|| panic!("no {element} `{id}` in\n{text}"))
}

#[test]
fn injections_without_a_stated_substation_terminal_get_their_own_xiidm_node() {
    let p = helpers::parse_str(PARTIAL_SUBSTATION_DATA, "psse").unwrap();
    let out = helpers::emit_value(&p.network, TargetFormat::Xiidm).unwrap();
    let node = |element: &str, id: &str| {
        let line = xiidm_element(&out.text, element, id);
        let at = line
            .find(" node=\"")
            .unwrap_or_else(|| panic!("no node: {line}"))
            + 7;
        line[at..line[at..].find('"').unwrap() + at].to_owned()
    };
    let l1 = node("load", "bus-2");
    let l2 = node("load", "bus-2-2");
    let svc = node("staticVarCompensator", "bus-2-3");
    // An XIIDM node holds one equipment terminal; each added node joins the
    // stated one through an internal connection.
    assert_ne!(l1, l2);
    assert_ne!(l1, svc);
    assert_ne!(l2, svc);
    for added in [&l2, &svc] {
        assert!(
            out.text.contains(&format!(
                "<iidm:internalConnection node1=\"{l1}\" node2=\"{added}\"/>"
            )),
            "{}",
            out.text
        );
    }
    assert!(
        out.render_diagnostics()
            .iter()
            .any(|line| line.starts_with("EMIT.XIIDM.VALUE_DEFAULTED")
                && line.contains("`load/bus-2-2` terminal 1")
                && line.contains("`static_var_compensator/bus-2-3` terminal 1")),
        "{:#?}",
        out.render_diagnostics()
    );
    let back = helpers::parse_str(&out.text, "xiidm").unwrap();
    assert_eq!(back.network.loads().len(), 2);
    assert_eq!(back.network.static_var_compensators().len(), 1);
    // The internal connections keep all three on one calculated bus.
    let bus = back.network.loads()[0].bus;
    assert_eq!(back.network.loads()[1].bus, bus);
    assert_eq!(back.network.static_var_compensators()[0].bus, bus);
}

#[test]
fn uncovered_bus_gets_a_level_without_replacing_stated_nodes() {
    let mut p = helpers::parse_str(PARTIAL_SUBSTATION_DATA, "psse").unwrap();
    p.network.generators_mut()[0].active_power_control =
        Some(powerio_tx::ActivePowerControl::new(true));
    for uid in ["bus-1", "B1", "powerio-vl-1", "powerio-substation-1"] {
        p.network.generators_mut()[0].uid = Some(uid.to_owned());
        for target in [TargetFormat::Xiidm, TargetFormat::Jiidm] {
            let out = helpers::emit_value(&p.network, target).unwrap();
            let diagnostics = out.render_diagnostics();
            assert!(
                diagnostics.iter().any(
                    |line| line.contains("VALUE_DEFAULTED") && line.contains("uncovered bus 1")
                ),
                "{diagnostics:#?}"
            );
            assert!(
                !diagnostics
                    .iter()
                    .any(|line| line.contains("RECORD_DROPPED")),
                "{diagnostics:#?}"
            );
            let back = helpers::parse_str(&out.text, target.token())
                .unwrap()
                .network;
            assert_eq!(back.buses().len(), 2);
            assert_eq!(back.branches().len(), 1);
            assert_eq!(back.generators().len(), 1);
            assert_eq!(back.loads().len(), 2);
            let generator = &back.generators()[0];
            assert_eq!(generator.uid.as_deref(), Some(uid));
            assert!(generator.active_power_control.is_some());
            assert_eq!(back.branches()[0].from, generator.bus);
            assert_eq!(back.branches()[0].to, back.loads()[0].bus);
            assert_ne!(generator.bus, back.loads()[0].bus);
            let detailed = back.detailed_connectivity().as_ref().unwrap();
            assert_eq!(detailed.voltage_levels.len(), 2);
            assert_eq!(detailed.bus_breaker_buses.len(), 1);
            assert_eq!(detailed.internal_connections.len(), 3);
            // Nothing derived is written back into the source hierarchy.
            assert_eq!(
                p.network
                    .detailed_connectivity()
                    .as_ref()
                    .unwrap()
                    .voltage_levels
                    .len(),
                1
            );
        }
    }
}

#[test]
fn active_power_control_never_references_an_omitted_injection() {
    let mut parsed = helpers::parse_str(PARTIAL_SUBSTATION_DATA, "psse").unwrap();
    parsed.network.generators_mut()[0].active_power_control =
        Some(powerio_tx::ActivePowerControl::new(true));
    let mut battery = powerio_tx::Storage::new(BusId(1));
    battery.uid = Some("omitted-battery".into());
    battery.active_power_control = Some(powerio_tx::ActivePowerControl::new(true));
    parsed.network.storage_mut().push(battery);
    // A stated but unusable terminal cannot be repaired by adding a level.
    let detailed =
        std::sync::Arc::make_mut(parsed.network.detailed_connectivity_mut().as_mut().unwrap());
    for (kind, id) in [("generator", "bus-1"), ("storage", "omitted-battery")] {
        let mut terminal = detailed.terminals[0].clone();
        terminal.equipment = powerio_core::ComponentId::new(kind, id).unwrap();
        terminal.node = None;
        detailed.terminals.push(terminal);
    }
    for target in [TargetFormat::Xiidm, TargetFormat::Jiidm] {
        let out = helpers::emit_value(&parsed.network, target).unwrap();
        assert!(
            !out.text.contains("<apc:activePowerControl "),
            "{}",
            out.text
        );
        assert!(
            !out.text.contains("\"activePowerControl\" :"),
            "{}",
            out.text
        );
        assert!(out.render_diagnostics().iter().any(|finding| {
            finding.contains("RECORD_DROPPED") && finding.contains("generator/bus-1")
        }));
        for component in ["generator/bus-1", "storage/omitted-battery"] {
            assert!(out.render_diagnostics().iter().any(|finding| {
                finding.contains("FIELD_DROPPED")
                    && finding.contains(component)
                    && finding.contains("activePowerControl")
            }));
        }
        helpers::parse_str(&out.text, target.token()).unwrap();
    }
}

#[test]
fn slack_terminal_never_references_a_partly_placeable_branch() {
    let mut parsed = helpers::parse_str(PARTIAL_SUBSTATION_DATA, "psse").unwrap();
    parsed.network.generators_mut().clear();
    parsed.network.loads_mut().clear();
    // The reference is the covered end of a branch whose other end cannot
    // be placed. A terminal record alone does not mean the branch was emitted.
    for bus in parsed.network.buses_mut() {
        bus.kind = if bus.id == BusId(2) {
            powerio_tx::BusType::Ref
        } else {
            powerio_tx::BusType::Pq
        };
    }
    let detailed =
        std::sync::Arc::make_mut(parsed.network.detailed_connectivity_mut().as_mut().unwrap());
    let mut terminal = detailed.terminals[0].clone();
    terminal.equipment = powerio_core::ComponentId::new("branch", "1-2").unwrap();
    terminal.terminal = 2;
    detailed.terminals.clear();
    let mut unusable = terminal.clone();
    unusable.terminal = 1;
    unusable.node = None;
    detailed.terminals.push(unusable);
    detailed.terminals.push(terminal);
    for target in [TargetFormat::Xiidm, TargetFormat::Jiidm] {
        let out = helpers::emit_value(&parsed.network, target).unwrap();
        assert!(!out.text.contains("slackTerminal id="), "{}", out.text);
        assert!(!out.text.contains("\"slackTerminal\" :"), "{}", out.text);
        assert!(out.render_diagnostics().iter().any(|finding| {
            finding.contains("RECORD_DROPPED") && finding.contains("branch/1-2")
        }));
        assert!(out.render_diagnostics().iter().any(|finding| {
            finding.contains("FIELD_DROPPED")
                && finding.contains("branch/1-2")
                && finding.contains("slackTerminal")
        }));
        helpers::parse_str(&out.text, target.token()).unwrap();
    }
}

#[test]
fn a_stated_terminal_with_no_bus_or_node_drops_its_equipment_with_a_diagnostic() {
    let mut p = helpers::parse_str(PARTIAL_SUBSTATION_DATA, "psse").unwrap();
    let detailed = p.network.detailed_connectivity_mut().as_mut().unwrap();
    let detailed = std::sync::Arc::make_mut(detailed);
    let terminal = detailed
        .terminals
        .iter_mut()
        .find(|terminal| terminal.equipment.local_id() == "bus-2")
        .unwrap();
    terminal.node = None;
    let out = helpers::emit_value(&p.network, TargetFormat::Xiidm).unwrap();
    assert!(
        !out.text.contains("<iidm:load id=\"bus-2\""),
        "{}",
        out.text
    );
    assert!(
        out.render_diagnostics()
            .iter()
            .any(|line| line.starts_with("EMIT.XIIDM.RECORD_DROPPED")
                && line.contains("`load/bus-2` has no bus or node")),
        "{:#?}",
        out.render_diagnostics()
    );
    helpers::parse_str(&out.text, "xiidm").unwrap();
}

#[test]
fn remote_facts_regulation_without_a_terminal_is_reported_in_xiidm() {
    let raw = "0,100,35,0,1,60 / synthetic
CASE
COMMENT
0 / END OF SYSTEM-WIDE DATA, BEGIN BUS DATA
1,'HV',230,3,1,1,1,1,0
2,'LV',115,1,1,1,1,1,0
0 / END OF BUS DATA, BEGIN FACTS DEVICE DATA
'F1',1,0,1,0,0,1.02,100,9999,0.9,1.1,1,0,0.05,100,1,0,0,0,2,0,''
0 / END OF FACTS DEVICE DATA
Q
";
    let p = helpers::parse_str(raw, "psse").unwrap();
    assert!(
        p.network.static_var_compensators()[0]
            .regulating_terminal
            .is_none()
    );
    let out = helpers::emit_value(&p.network, TargetFormat::Xiidm).unwrap();
    assert!(
        out.render_diagnostics()
            .iter()
            .any(|line| line.starts_with("EMIT.XIIDM.FIELD_DROPPED")
                && line.contains("static var compensator `bus-1` regulates bus 2")),
        "{:#?}",
        out.render_diagnostics()
    );
}

fn raw_case(rev: u32, records: &str) -> String {
    format!(
        "0,100,{rev},0,1,60\nTWO BUSES\nCOMMENT\n\
         1,'NORTH',230,3,1,1,1,1,0\n\
         2,'SOUTH',230,1,1,1,1,1,0\n\
         {records}\n0\nQ\n"
    )
}

#[test]
fn bare_markers_preserve_loads_and_the_revision_specific_section_order() {
    for rev in 32..=35 {
        let switches = if rev >= 34 { "0\n" } else { "" };
        // The switch block first appears in revision 34. After the branch
        // block, pass through transformer, area and DC blocks to OWNER.
        let raw = raw_case(
            rev,
            &format!(
                "0\n2,'A',1,1,1,42,13,0,0,0,0,1,1\n\
                 0\n0\n0\n0\n{switches}0\n0\n0\n0\n0\n0\n0\n0\n0\n\
                 1,'LOCAL'\n0\n'STAT',2,0,1,0,0,1,45"
            ),
        );
        let parsed = helpers::parse_str(&raw, "psse").unwrap();
        let loads = parsed.network.loads();
        assert_eq!(loads.len(), 1, "revision {rev}");
        assert_eq!(loads[0].bus, BusId(2));
        assert!((loads[0].p - 42.0).abs() < 1e-12);
        assert!((loads[0].q - 13.0).abs() < 1e-12);
        let svcs = parsed.network.static_var_compensators();
        assert_eq!(svcs.len(), 1, "revision {rev}");
        assert_eq!(svcs[0].extras["psse_name"], "STAT");
        assert!(
            parsed
                .diagnostics
                .iter()
                .any(|d| d.message().contains("OWNER section"))
        );
        if rev != 32 {
            assert_eq!(parsed.emit(TargetFormat::Psse { rev }).unwrap().text, raw);
        }
    }
}

#[test]
fn an_unknown_marker_cannot_hide_the_next_populated_section() {
    let raw = raw_case(
        35,
        "0 / BEGIN OPTIONAL DATA\n1,'OPTION'\n0\n2,'L',1,1,1,42,13",
    );
    let error = helpers::parse_str(&raw, "psse").unwrap_err();
    assert!(error.to_string().contains("section"), "{error}");
}

#[test]
fn facts_require_j_at_the_original_raw_line() {
    for fields in ["'A',2", "'A',2,", "'A',2, ,1,0,0,1,50"] {
        for eol in ["\n", "\r\n"] {
            let raw = raw_case(33, &format!("0 / BEGIN FACTS DEVICE DATA\n\n  {fields}"))
                .replace('\n', eol);
            let error = helpers::parse_str(&raw, "psse").unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("FACTS device \"A\" is missing J at line 8 "),
                "{error}"
            );
            let spans = error.diagnostics()[0].spans();
            assert_eq!(spans.len(), 1);
            let start = u64::try_from(raw.find(fields).unwrap()).unwrap();
            assert_eq!(spans[0].byte_start(), start);
            assert_eq!(
                spans[0].byte_end(),
                start + u64::try_from(fields.len()).unwrap()
            );
        }
    }
}

#[test]
fn facts_require_j_at_the_original_rawx_row() {
    for (facts, index) in [
        (json!({"fields":["name","ibus"],"data":[["F1",1]]}), 0),
        (
            json!({"fields":["name","ibus","jbus"],"data":[["S",1,2],["F1",1,null]]}),
            1,
        ),
    ] {
        let mut doc = source();
        doc["network"]["facts"] = facts;
        let error = helpers::parse_str(&doc.to_string(), "rawx").unwrap_err();
        let expected = format!("FACTS device \"F1\" is missing J at RAWX row {index} ");
        assert!(error.to_string().contains(&expected), "{error}");
        assert!(!error.to_string().contains("line "), "{error}");
        assert_eq!(error.diagnostics()[0].spans(), []);
    }
}

#[test]
fn series_facts_each_report_their_source_identity_and_raw_span() {
    let records = ["'East',1,2,1", "'West',2,1,1"];
    let raw = raw_case(
        35,
        &format!(
            "0 / BEGIN OWNER DATA\n1,'LOCAL'\n0\n{}\n'STAT',2,0,1,0,0,1,45\n{}",
            records[0], records[1]
        ),
    )
    .replace('\n', "\r\n");
    let parsed = helpers::parse_str(&raw, "psse").unwrap();
    assert_eq!(parsed.network.static_var_compensators().len(), 1);
    let devices: Vec<_> = parsed
        .diagnostics
        .iter()
        .filter(|d| d.message().contains("series device"))
        .collect();
    assert_eq!(devices.len(), 2);
    for (i, device) in devices.into_iter().enumerate() {
        assert_eq!(device.code(), "READ.PSSE.SECTION_UNSUPPORTED");
        assert_eq!(device.details()["name"], ["East", "West"][i]);
        assert_eq!(device.details()["ibus"], 1 + i);
        assert_eq!(device.details()["jbus"], 2 - i);
        assert_eq!(device.spans().len(), 1);
        let span = &device.spans()[0];
        let start = u64::try_from(raw.find(records[i]).unwrap()).unwrap();
        assert_eq!(span.byte_start(), start);
        assert_eq!(
            span.byte_end(),
            start + u64::try_from(records[i].len()).unwrap()
        );
    }
    assert_eq!(
        parsed.emit(TargetFormat::Psse { rev: 35 }).unwrap().text,
        raw
    );
}

#[test]
fn rawx_series_findings_identify_the_original_rows_without_synthetic_byte_spans() {
    let mut doc = source();
    doc["network"]["facts"]["data"] = json!([
        ["N'1", 1, 2, 1, 1, 50, 0, 0],
        ["F1", 1, 0, 1, 1.02, 100, 2, 1],
        ["S2", 2, 1, 1, 1, 50, 0, 0]
    ]);
    let parsed = parse(&doc);
    assert!(
        !parsed
            .diagnostics
            .iter()
            .any(|d| d.message().contains("replaced with spaces"))
    );
    assert_eq!(parsed.network.static_var_compensators().len(), 1);
    let devices: Vec<_> = parsed
        .diagnostics
        .iter()
        .filter(|d| d.message().contains("series device"))
        .collect();
    assert_eq!(devices.len(), 2);
    for (i, device) in devices.into_iter().enumerate() {
        assert_eq!(device.details()["name"], ["N'1", "S2"][i]);
        assert_eq!(device.details()["ibus"], 1 + i);
        assert_eq!(device.details()["jbus"], 2 - i);
        assert_eq!(device.details()["row"], 2 * i);
        assert_eq!(device.spans(), []);
    }
    assert_eq!(
        parsed.emit(TargetFormat::PsseRawx).unwrap().text,
        doc.to_string()
    );
}

#[test]
fn a_quoted_zero_is_a_facts_name() {
    let raw = raw_case(
        35,
        "0 / BEGIN FACTS DEVICE DATA\n'0',1,2,1\n\"0\",2,0,1,0,0,1,50",
    );
    let parsed = helpers::parse_str(&raw, "psse").unwrap();
    assert_eq!(parsed.network.static_var_compensators().len(), 1);
    assert_eq!(
        parsed.network.static_var_compensators()[0].extras["psse_name"],
        "0"
    );
    assert!(
        parsed
            .diagnostics
            .iter()
            .any(|d| d.details().get("name") == Some(&json!("0")) && d.details()["jbus"] == 2)
    );
    let mut doc = source();
    doc["network"]["facts"]["data"][0][0] = json!("0");
    doc["network"]["subterm"]["data"][1][3] = json!("0");
    assert_eq!(
        parse(&doc).network.static_var_compensators()[0].extras["psse_name"],
        "0"
    );
}

#[test]
fn matpower_reports_the_loss_of_shunt_facts_even_when_out_of_service() {
    for mode in [0, 1] {
        let raw = raw_case(
            35,
            &format!("0 / BEGIN FACTS DEVICE DATA\n'V',2,0,{mode},0,0,1.02,45"),
        );
        let parsed = helpers::parse_str(&raw, "psse").unwrap();
        assert_eq!(parsed.network.static_var_compensators().len(), 1);
        let converted = parsed.emit(TargetFormat::Matpower).unwrap();
        let losses = converted
            .diagnostics
            .iter()
            .filter(|d| {
                d.code() == "EMIT.MATPOWER.RECORD_DROPPED"
                    && d.message().contains("static var compensator at bus 2")
            })
            .count();
        assert_eq!(losses, 1, "mode {mode}: {:?}", converted.diagnostics);
        let echoed = parsed.emit(TargetFormat::Psse { rev: 35 }).unwrap();
        assert_eq!(echoed.text, raw);
        assert!(
            echoed
                .diagnostics
                .iter()
                .all(|d| d.code() != "EMIT.MATPOWER.RECORD_DROPPED")
        );
    }
}

#[test]
fn bare_markers_retain_the_powsybl_revision_32_equipment() {
    let raw = include_str!("../../tests/data/psse/ExampleVersion32_exported.raw")
        .lines()
        .map(|line| {
            if line.starts_with("0 / END OF") {
                "0"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let parsed = helpers::parse_str(&raw, "psse").unwrap();
    let net = &parsed.network;
    assert_eq!(net.loads().len(), 2);
    assert!((net.loads().iter().map(|load| load.p).sum::<f64>() - 23.631).abs() < 1e-10);
    assert_eq!(net.generators().len(), 1);
    assert_eq!(net.branches().len(), 8);
    assert_eq!(net.shunts().len(), 2);
}

#[test]
fn bare_markers_keep_substation_terminals_linked_to_their_equipment() {
    for rev in [34, 35] {
        let raw = raw_case(
            rev,
            "0\n2,'L1',1,1,1,42,13\n0 / BEGIN OWNER DATA\n0\n\
             'F1',1,0,1,0,0,1,50\n0\n0\n0\n0\n\
             1,'SUB',0,0,0\n1,'REMOTE',2,1,1,0\n2,'LOCAL',1,1,1,0\n\
             0\n0\n2,1,'L','L1'\n1,2,'A','F1'\n0",
        );
        let parsed = helpers::parse_str(&raw, "psse").unwrap();
        let detail = parsed.network.detailed_connectivity().as_deref().unwrap();
        assert_eq!(detail.substations.len(), 1);
        assert_eq!(detail.connectivity_nodes.len(), 2);
        assert_eq!(detail.terminals.len(), 2);
    }
}

#[test]
fn matpower_distinguishes_compensators_on_the_same_bus() {
    let raw = raw_case(
        35,
        "0 / BEGIN FACTS DEVICE DATA\n'F1',2,0,1,0,0,1,45\n'F2',2,0,0,0,0,1,35",
    );
    let parsed = helpers::parse_str(&raw, "psse").unwrap();
    let converted = parsed.emit(TargetFormat::Matpower).unwrap();
    for name in ["F1", "F2"] {
        assert_eq!(
            converted
                .diagnostics
                .iter()
                .filter(|d| d.code() == "EMIT.MATPOWER.RECORD_DROPPED"
                    && d.message().contains("static var compensator at bus 2")
                    && d.message().contains(name))
                .count(),
            1
        );
    }
}

#[test]
fn missing_or_invalid_facts_buses_identify_the_input_record() {
    for fields in ["'Bad',,2", "'Bad',1,-1", "'Bad',1,0.5", "'Bad',1,nan"] {
        let raw = raw_case(35, &format!("0 / BEGIN FACTS DATA\n'S',1,2\n{fields}"));
        let error = helpers::parse_str(&raw, "psse").unwrap_err();
        assert!(error.to_string().contains("line 8"), "{error}");
    }
    for (i, j) in [
        (json!(null), json!(2)),
        (json!(1), json!(" ")),
        (json!(1), json!(-1)),
        (json!(1), json!(0.5)),
        (json!(1), json!("NaN")),
    ] {
        let mut doc = source();
        doc["network"]["facts"] =
            json!({"fields":["name","ibus","jbus"], "data":[["S",1,2],["Bad",i,j]]});
        let error = helpers::parse_str(&doc.to_string(), "rawx").unwrap_err();
        assert!(error.to_string().contains("RAWX row 1"), "{error}");
        assert_eq!(error.diagnostics()[0].spans(), []);
    }
}

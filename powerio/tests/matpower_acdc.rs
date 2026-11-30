use powerio::{Destination, EmittedOutput, PioModule, PioValue, Source};
const TAG: &str = "powerio.BalancedAcDcNetwork";
const CASE: &str = include_str!("../../tests/data/pglib-hvdc/case5_3_he.m");
fn source(name: &str, text: &str) -> Source {
    Source::from_memory(name, text.as_bytes().to_vec()).unwrap()
}
fn parse(text: &str) -> PioModule<PioValue> {
    powerio::parse(source("case5.m", text)).unwrap()
}
fn network(m: &PioModule<PioValue>) -> &powerio::BalancedNetwork {
    let PioValue::BalancedNetwork(n) = m.value() else {
        panic!()
    };
    n
}
fn bytes(r: powerio_core::EmitResult) -> Vec<u8> {
    let EmittedOutput::Memory { mut artifacts } = r.into_output() else {
        panic!()
    };
    artifacts.pop().unwrap().into_bytes()
}
fn stored(m: &PioModule<PioValue>) -> serde_json::Value {
    serde_json::from_slice(&bytes(
        powerio::serialize(m, Destination::memory("x.json").unwrap()).unwrap(),
    ))
    .unwrap()
}
fn read_json(v: &serde_json::Value) -> Result<PioModule<PioValue>, powerio_core::Error> {
    powerio::deserialize(source("x.json", &v.to_string()))
}

#[test]
fn case5_typed_import_echo_ir_and_fresh_export() {
    let m = parse(CASE);
    let e = network(&m).ac_dc_equivalent().unwrap();
    assert_eq!(
        (e.buses.len(), e.branches.len(), e.stations.len()),
        (3, 3, 3)
    );
    assert_eq!(e.pole_count, 2);
    assert_eq!(
        bytes(powerio::emit(&m, "matpower-acdc", Destination::memory("x.m").unwrap()).unwrap()),
        CASE.as_bytes()
    );
    let document = stored(&m);
    assert_eq!(document["value"]["data"]["type"], TAG);
    assert_eq!(network(&m).source_format().name(), "matpower-acdc");
    let restored = read_json(&document).unwrap();
    let output = powerio::emit(
        &restored,
        "matpower-acdc",
        Destination::memory("fresh.m").unwrap(),
    )
    .unwrap();
    let map = output.element_map().unwrap();
    assert_eq!(map.format(), "matpower-acdc");
    assert_eq!(map.bus().count(), network(&m).buses().len());
    let fresh = bytes(output);
    let fresh = String::from_utf8(fresh).unwrap();
    assert!(fresh.contains("mpc.convdc = ["));
    assert_eq!(network(&parse(&fresh)).ac_dc_equivalent(), Some(e));
    assert!(powerio::emit(&m, "matpower", Destination::memory("x.m").unwrap()).is_err());
    assert!(powerio::emit(&restored, "psse", Destination::memory("x.raw").unwrap()).is_err());
    assert!(
        powerio::parse(
            source("x.m", CASE).with_format(powerio_tx::parse_format_id("matpower").unwrap())
        )
        .is_err()
    );
}

#[test]
fn committed_station_edit_reaches_fresh_matpower_output() {
    let mut module = parse(CASE);
    let producer = module.producer().clone();
    let mut edit = module.stage_edit();
    let PioValue::BalancedNetwork(net) = edit.value_mut() else {
        unreachable!()
    };
    let mut equipment = net.ac_dc_equivalent().unwrap().clone();
    equipment.stations[0].settings.pcc_withdrawal_mw = -12.5;
    net.set_ac_dc_equivalent(Some(equipment)).unwrap();
    let history = powerio_core::HistoryEntry::new(
        powerio_core::HistoryId::new("setpoint").unwrap(),
        powerio_core::HistoryKind::Edit,
        "change converter setpoint",
    )
    .unwrap();
    edit.commit(producer, history).unwrap();
    let fresh = bytes(
        powerio::emit(
            &module,
            "matpower-acdc",
            Destination::memory("fresh.m").unwrap(),
        )
        .unwrap(),
    );
    let result = parse(std::str::from_utf8(&fresh).unwrap());
    assert_eq!(
        network(&result).ac_dc_equivalent(),
        network(&module).ac_dc_equivalent()
    );
    assert_ne!(fresh, CASE.as_bytes());
}

#[test]
fn acdc_record_is_checked_in_every_nested_container() {
    let document = stored(&parse(CASE));
    let net = document["value"]["data"].clone();
    let times = serde_json::json!([{"label":"t0"}]);
    let ts = serde_json::json!({"time_points":times,"values":[net]});
    let sc = |candidate: serde_json::Value| serde_json::json!({"scenarios":[{"id":"s0","value":candidate}]});
    for (kind, data) in [
        ("powerio.BalancedNetwork", net.clone()),
        (
            "powerio.OperatingPoint<powerio.BalancedNetwork>",
            serde_json::json!({"network":net,"quantities":{}}),
        ),
        ("powerio.TimeSeries<powerio.BalancedNetwork>", ts.clone()),
        (
            "powerio.ScenarioSet<powerio.BalancedNetwork>",
            sc(net.clone()),
        ),
        (
            "powerio.ScenarioSet<powerio.TimeSeries<powerio.BalancedNetwork>>",
            sc(ts),
        ),
        (
            "powerio.ScenarioSet<powerio.TimeSeries<powerio.OperatingPoint<powerio.BalancedNetwork>>>",
            sc(serde_json::json!({"network":net,"time_points":times,"values":[{"quantities":{}}]})),
        ),
        (
            "powerio.TimeSeries<powerio.OperatingPoint<powerio.BalancedNetwork>>",
            serde_json::json!({"network":net,"time_points":times,"values":[{"quantities":{}}]}),
        ),
        (
            "powerio.ScenarioSet<powerio.OperatingPoint<powerio.BalancedNetwork>>",
            serde_json::json!({"network":net,"scenarios":[{"id":"s0","quantities":{}}]}),
        ),
    ] {
        let mut candidate = document.clone();
        candidate["value"] = serde_json::json!({"type":kind,"data":data});
        candidate.as_object_mut().unwrap().remove("source_map");
        let module = read_json(&candidate).unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert_eq!(stored(&module)["value"], candidate["value"], "{kind}");
        let mistagged = serde_json::to_string(&candidate)
            .unwrap()
            .replace(TAG, "powerio.UnknownNetwork");
        assert!(
            read_json(&serde_json::from_str(&mistagged).unwrap()).is_err(),
            "{kind}"
        );
    }
    let ordinary = powerio::parse(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/data/case9.m"
    ))
    .unwrap();
    let body = &stored(&ordinary)["value"]["data"];
    assert!(body.get("buses").is_some());
    assert!(body.get("type").is_none());
}

#[test]
fn legacy_calculations_refuse_before_normalization_or_supply_filtering() {
    let m = parse(CASE);
    let n = network(&m);
    assert!(n.to_normalized().is_err());
    assert!(powerio::AcPfInstance::from_network(n.clone()).is_err());
    assert!(powerio::DcPfInstance::from_network(n.clone()).is_err());
    assert!(powerio::AcOpfInstance::from_network(n.clone()).is_err());
    assert!(powerio::DcOpfInstance::from_network(n.clone()).is_err());
    let mut copy = n.clone();
    let before = serde_json::to_value(&copy).unwrap();
    let r = copy.assign_island_references(powerio_tx::IslandReferencePolicy::Stated);
    assert!(
        r.diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code() == "REQUEST.ACDC.UNSUPPORTED")
    );
    assert_eq!(serde_json::to_value(&copy).unwrap(), before);
    let mut e = n.ac_dc_equivalent().unwrap().clone();
    e.stations[0].settings.pcc_withdrawal_mvar = 13.0;
    copy.set_ac_dc_equivalent(Some(e)).unwrap();
    assert_ne!(copy.ac_dc_equivalent(), n.ac_dc_equivalent());
}

#[test]
fn malformed_extensions_never_fall_back_to_ac_only() {
    let ordinary = include_str!("../../tests/data/case9.m");
    assert!(
        powerio::parse(source(
            "indexed.m",
            &format!("{ordinary}\nmpc.convdc(1,:) = [1 2 3];\n")
        ))
        .is_err()
    );
    for bad in [
        format!("{CASE}\nmpc.busdc = [];\n"),
        CASE.replace("mpc.dcpol=2;", "mpc.dcpol=3;"),
        CASE.replace("mpc.dcpol=2;", ""),
        CASE.replace("mpc.dcconv = [", "mpc.dcconv = [\n1 2 3;"),
        format!("{CASE}\nmpc.gendc = [1 2 3];\n"),
        CASE.replace(
            "%column_names%   busdc_i grid",
            "%column_names%   wrong grid",
        ),
    ] {
        assert!(powerio::parse(source("bad.m", &bad)).is_err());
    }
}

#[test]
fn nonliteral_assignments_and_unsupported_electrical_tables_are_located() {
    let start = CASE.find("mpc.dcbranch = [").unwrap();
    let end = start + CASE[start..].find("];").unwrap() + 2;
    let rows = &CASE[start + "mpc.dcbranch = ".len()..end];
    let case = format!(
        "{}branch_rows = {rows}\nmpc.dcbranch = branch_rows;{}",
        &CASE[..start],
        &CASE[end..]
    );
    for (input, field) in [
        (case, "dcbranch"),
        (CASE.replace("mpc.dcpol=2;", "mpc.dcpol = [1 2];"), "dcpol"),
        (CASE.replace("mpc.dcpol=2;", "mpc.dcpol = 1+1;"), "dcpol"),
        (format!("{CASE}\nmpc.pst = [1 2 3];"), "pst"),
        (format!("{CASE}\nmpc.ne_branch = [1 2 3];"), "ne_branch"),
    ] {
        let error = powerio::parse(source("bad.m", &input)).unwrap_err();
        assert_eq!(
            error.diagnostics()[0].code(),
            "PARSE.MATPOWER_ACDC.MALFORMED"
        );
        assert!(error.to_string().contains(field));
        let span = &error.diagnostics()[0].spans()[0];
        assert!(
            input[usize::try_from(span.byte_start()).unwrap()
                ..usize::try_from(span.byte_end()).unwrap()]
                .contains(field)
        );
    }
    let ordinary = include_str!("../../tests/data/case9.m");
    let hidden = format!("{ordinary}\nx = 1; mpc.dcbranch = make_dc_branches();");
    assert!(powerio::parse(source("hidden.m", &hidden)).is_err());
    let commented = format!("{ordinary}\n%{{\nmpc.dcpol = nonsense;\n%}}");
    assert!(network(&parse(&commented)).ac_dc_equivalent().is_none());
    let module = parse(&format!("{ordinary}\nmpc.vendor_notes_ne = [];"));
    assert!(network(&module).ac_dc_equivalent().is_none());
}

#[test]
fn extended_cases_require_literal_and_unambiguous_ac_tables() {
    let start = CASE.find("mpc.branch = [").unwrap();
    let end = start + CASE[start..].find("];").unwrap() + 2;
    let literal = &CASE[start..end];
    for replacement in [
        String::from("mpc.branch = read_table();"),
        literal.replace("];", "] / 100;"),
        format!("{literal}\nmpc.branch = [];"),
    ] {
        let mut text = CASE.to_owned();
        text.replace_range(start..end, &replacement);
        let error = powerio::parse(source("bad.m", &text)).unwrap_err();
        assert_eq!(
            error.diagnostics()[0].code(),
            "PARSE.MATPOWER_ACDC.MALFORMED"
        );
        assert!(error.to_string().contains("mpc.branch"));
    }
}

#[test]
fn commented_rows_and_closing_delimiters_do_not_become_equipment() {
    let quoted = CASE.replace(
        "mpc.dcbranch = [",
        "mpc.dcbranch = [\n%{\n4 5 0.1 0 0 1 1 1 1;\n%{\n];\n%}\n%}\n",
    );
    let input = format!(
        "{quoted}\nmpc.bus_name = {{\n%{{\n'ignored'}};\n%}}\n'PCC 50%'; 'B2'; 'B3'; 'B4'; 'B5'\n}};\n"
    );
    let m = parse(&input);
    let net = network(&m);
    assert_eq!(
        net.ac_dc_equivalent(),
        network(&parse(CASE)).ac_dc_equivalent()
    );
    assert_eq!(net.buses()[0].name.as_deref(), Some("PCC 50%"));
}

#[test]
fn untagged_and_mixed_ir_refuse_equipment() {
    let original = stored(&parse(CASE));
    let extended = &original["value"]["data"]["value"];
    let mut bare = extended["network"].clone();
    bare["ac_dc_equivalent"] = extended["equipment"].clone();
    let mut standalone = original.clone();
    standalone["value"]["data"] = bare.clone();
    assert!(read_json(&standalone).is_err());
    let mut mixed = original;
    mixed["value"]["data"]["value"]["network"] = bare;
    assert!(read_json(&mixed).is_err());
}

#[test]
fn egret_series_refuses_a_later_acdc_point_before_creating_the_destination() {
    let plain = network(&parse(include_str!("../../tests/data/case9.m"))).clone();
    let extended = network(&parse(CASE)).clone();
    let points = vec![
        powerio_core::TimePoint::new("a", None).unwrap(),
        powerio_core::TimePoint::new("b", None).unwrap(),
    ];
    let module =
        PioModule::new(powerio_core::TimeSeries::new(points, vec![plain, extended]).unwrap());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("series.json");
    let error = powerio::emit(&module, "egret-json", &path).unwrap_err();
    assert_eq!(error.diagnostics()[0].code(), "REQUEST.ACDC.UNSUPPORTED");
    assert!(!path.exists());
}

fn change_first_row(text: &str, table: &str, changes: &[(usize, &str)]) -> String {
    let start = text.find(&format!("mpc.{table} = [")).unwrap();
    let row_start = text[start..].find('\n').unwrap() + start + 1;
    let row_end = text[row_start..].find(';').unwrap() + row_start;
    let mut row: Vec<_> = text[row_start..row_end]
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    for &(column, value) in changes {
        value.clone_into(&mut row[column]);
    }
    format!(
        "{}{}{}",
        &text[..row_start],
        row.join(" "),
        &text[row_end..]
    )
}

#[test]
fn asymmetric_conventions_unused_settings_and_disabled_parameters_survive() {
    let input = change_first_row(
        CASE,
        "dcconv",
        &[
            (2, "2"),
            (4, "17"),
            (5, "-13"),
            (10, "0"),
            (13, "0"),
            (16, "0"),
            (17, "220"),
            (21, "0"),
            (24, "2.1"),
            (25, "3.4"),
            (26, "0"),
            (27, "-8"),
            (28, "1.03"),
            (29, "0.02"),
            (30, "91"),
            (31, "-57"),
            (32, "43"),
            (33, "-19"),
        ],
    );
    let m = parse(&input);
    let n = network(&m);
    let e = n.ac_dc_equivalent().unwrap();
    let c = &e.stations[0];
    assert!((c.settings.pcc_withdrawal_mw + 17.0).abs() < 1e-12);
    assert!((c.settings.pcc_withdrawal_mvar - 13.0).abs() < 1e-12);
    assert!((c.valve_reactive_mvar.min + 19.0).abs() < 1e-12);
    assert!((c.valve_reactive_mvar.max - 43.0).abs() < 1e-12);
    assert!(!c.in_service && !c.transformer.enabled && !c.filter_enabled && !c.reactor.enabled);
    assert!((c.ac_base_kv - 220.0).abs() < 1e-12);
    let restored = read_json(&stored(&m)).unwrap();
    let output = bytes(
        powerio::emit(
            &restored,
            "matpower-acdc",
            Destination::memory("x.m").unwrap(),
        )
        .unwrap(),
    );
    assert_eq!(
        network(&parse(&String::from_utf8(output).unwrap())).ac_dc_equivalent(),
        Some(e)
    );
    // Disabled records still require valid references and integral flags.
    for (col, value) in [
        (0, "999"),
        (1, "999"),
        (6, "0.5"),
        (10, "2"),
        (21, "-1"),
        (2, "4"),
    ] {
        let bad = change_first_row(&input, "dcconv", &[(col, value)]);
        assert!(
            powerio::parse(source("bad.m", &bad)).is_err(),
            "column {col}"
        );
    }
}

#[test]
fn dc_grid_labels_zero_ratings_parallel_records_and_bus_namespaces_are_preserved() {
    let input = change_first_row(CASE, "dcbus", &[(1, "99"), (2, "7")]);
    let input = change_first_row(&input, "dcbranch", &[(5, "0")]);
    let m = parse(&input);
    let e = network(&m).ac_dc_equivalent().unwrap();
    assert_eq!(e.buses[0].source_grid, 99);
    assert!(e.buses[0].withdrawal_mw > 0.0);
    assert!(e.branches[0].ratings_mw[0].abs() < 1e-12);
    // Reusing the first station's endpoint does not merge station identities.
    let input = change_first_row(&input, "dcconv", &[(0, "2"), (1, "3")]);
    let m = parse(&input);
    let e = network(&m).ac_dc_equivalent().unwrap();
    assert_eq!(e.stations[0].dc_bus, e.stations[1].dc_bus);
    assert_ne!(e.stations[0].component, e.stations[1].component);
    for bad in [
        change_first_row(CASE, "dcbus", &[(0, "2")]),
        change_first_row(CASE, "dcbus", &[(0, "1.5")]),
        change_first_row(CASE, "dcbranch", &[(8, "0"), (0, "999")]),
    ] {
        assert!(powerio::parse(source("bad.m", &bad)).is_err());
    }
}

#[test]
fn explicit_subsets_and_bus_remaps_preserve_dc_records_and_references() {
    let m = parse(CASE);
    let n = network(&m);
    let e = n.ac_dc_equivalent().unwrap();
    let all: std::collections::BTreeSet<_> = n.buses().iter().map(|b| b.id).collect();
    assert_eq!(n.subset_buses(&all).network.ac_dc_equivalent(), Some(e));
    let kept = std::collections::BTreeSet::from([powerio::BusId(2)]);
    let subset = n.subset_buses(&kept).network;
    let sub = subset.ac_dc_equivalent().unwrap();
    assert_eq!(sub.buses, e.buses);
    assert_eq!(sub.branches, e.branches);
    assert_eq!(sub.stations.len(), 1);
    subset.validate().unwrap();
    let mut merged = n.clone();
    merged.merge_bus(powerio::BusId(3), powerio::BusId(2));
    merged.validate().unwrap();
    assert_eq!(
        merged.ac_dc_equivalent().unwrap().stations[0].ac_bus,
        powerio::BusId(3)
    );
    assert_eq!(n.ac_dc_equivalent(), Some(e));
    let mut deenergized = n.clone();
    deenergized.de_energize_buses(&kept);
    assert!(!deenergized.ac_dc_equivalent().unwrap().stations[0].in_service);
}

#[test]
fn ir_rejects_invalid_electrical_data_in_a_tagged_record() {
    let d = stored(&parse(CASE));
    for (pointer, value) in [
        (
            "/value/data/value/equipment/stations/0/ac_bus",
            serde_json::json!(999),
        ),
        (
            "/value/data/value/equipment/pole_count",
            serde_json::json!(3),
        ),
        (
            "/value/data/value/equipment/branches/0/resistance_pu",
            serde_json::json!("NaN"),
        ),
        (
            "/value/data/value/equipment/stations/0/losses/constant_mw",
            serde_json::json!(-1),
        ),
    ] {
        let mut bad = d.clone();
        *bad.pointer_mut(pointer).unwrap() = value;
        assert!(read_json(&bad).is_err(), "{pointer}");
    }
}

#[test]
fn empty_dc_branches_allow_back_to_back_and_empty_metadata_does_not_block_calculations() {
    let m = parse(CASE);
    let mut n = network(&m).clone();
    let mut e = n.ac_dc_equivalent().unwrap().clone();
    e.buses.truncate(1);
    e.branches.clear();
    for c in &mut e.stations {
        c.dc_bus = e.buses[0].component.clone();
    }
    n.set_ac_dc_equivalent(Some(e.clone())).unwrap();
    let module = PioModule::new(n);
    let fresh = bytes(
        powerio::emit(
            &module,
            "matpower-acdc",
            Destination::memory("x.m").unwrap(),
        )
        .unwrap(),
    );
    assert_eq!(
        network(&parse(&String::from_utf8(fresh).unwrap())).ac_dc_equivalent(),
        Some(&e)
    );
    let ordinary = include_str!("../../tests/data/case9.m");
    let m = parse(&format!("{ordinary}\nmpc.dcpol = 2;\n"));
    assert!(powerio::AcPfInstance::from_network(network(&m).clone()).is_ok());
    assert!(
        network(&m)
            .to_normalized()
            .unwrap()
            .ac_dc_equivalent()
            .is_some()
    );
}

#[test]
fn declared_area_layout_survives_and_ragged_or_surplus_columns_fail() {
    let mut input = CASE.replace("Vdcmin  Cdc", "Vdcmin  Cdc area");
    let start = input.find("mpc.dcbus = [").unwrap();
    let end = start + input[start..].find("];").unwrap();
    let block = input[start..end].replace("0;", "0 7;");
    input.replace_range(start..end, &block);
    let m = parse(&input);
    let e = network(&m).ac_dc_equivalent().unwrap();
    assert!(e.buses.iter().all(|b| b.area == Some(7)));
    let restored = read_json(&stored(&m)).unwrap();
    let fresh = bytes(
        powerio::emit(
            &restored,
            "matpower-acdc",
            Destination::memory("x.m").unwrap(),
        )
        .unwrap(),
    );
    assert_eq!(
        network(&parse(&String::from_utf8(fresh).unwrap())).ac_dc_equivalent(),
        Some(e)
    );
    let bad = input.replace("Cdc area", "Cdc");
    assert!(powerio::parse(source("bad.m", &bad)).is_err());
    // Appending data to only one station is a ragged electrical table.
    let start = input.find("mpc.dcconv = [").unwrap();
    let end = start + input[start..].find(';').unwrap();
    input.insert_str(end, " 999");
    assert!(powerio::parse(source("bad.m", &input)).is_err());
}

#[test]
fn unsupported_exports_refuse_before_directory_or_source_shortcuts() {
    let m = parse(CASE);
    for target in [
        "pypsa-csv",
        "gridfm",
        "cgmes",
        "sincal-balanced",
        "powermodels-json",
    ] {
        assert!(
            powerio::emit(&m, target, Destination::memory("out").unwrap()).is_err(),
            "{target}"
        );
    }
}

#[cfg(feature = "gridfm")]
#[test]
fn direct_gridfm_builder_refuses_dc_equipment() {
    let m = parse(CASE);
    assert!(
        powerio_matrix::io::gridfm::build_gridfm_dataset(
            network(&m),
            0,
            &powerio_matrix::io::gridfm::GridfmOptions::default()
        )
        .is_err()
    );
}

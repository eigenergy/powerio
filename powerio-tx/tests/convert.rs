//! Structural tests for the format converters. PowerModels output is validated
//! value-for-value against PowerModels.jl in `benchmarks/validate_powermodels.jl`
//! (needs Julia); these tests pin the structure and the MATPOWER→hub mapping that
//! every converter shares, and run in plain `cargo test`.
mod helpers;
#[allow(unused_imports)]
use helpers::*;

use std::path::{Path, PathBuf};

use powerio_tx::{
    Area, BalancedNetwork, Branch, BranchCharging, BranchCurrentRatings, BranchRatingSet,
    BranchSolution, Bus, BusId, BusType, EmitOptions, Load, LoadVoltageModel, MissingGenCostPolicy,
    SourceFormat, TargetFormat, parse_gen_cost_csv,
};
use serde_json::Value;

mod common;
use common::json_approx_eq;

fn data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../tests/data")
        .join(name)
}

fn assert_close(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-12, "{actual} != {expected}");
}

const GOC3_TINY: &str = r#"{
  "network": {
    "general": {"base_norm_mva": 100.0},
    "bus": [
      {"uid": "bus_00", "base_nom_volt": 230.0, "vm_lb": 0.95, "vm_ub": 1.05, "initial_status": {"vm": 1.02, "va": 0.1}},
      {"uid": "bus_01", "base_nom_volt": 115.0, "vm_lb": 0.9, "vm_ub": 1.1, "initial_status": {"vm": 0.99, "va": -0.2}}
    ],
    "ac_line": [
      {"uid": "acl_000", "fr_bus": "bus_00", "to_bus": "bus_01", "r": 0.01, "x": 0.1, "b": 0.04, "mva_ub_nom": 2.0, "mva_ub_em": 2.5, "additional_shunt": 1, "g_fr": 0.001, "b_fr": 0.002, "g_to": 0.003, "b_to": 0.004, "initial_status": {"on_status": 1}}
    ],
    "two_winding_transformer": [
      {"uid": "xf_000", "fr_bus": "bus_01", "to_bus": "bus_00", "r": 0.02, "x": 0.2, "b": 0.0, "mva_ub_nom": 1.2, "mva_ub_em": 1.5, "tm_lb": 0.9, "tm_ub": 1.1, "ta_lb": -0.1, "ta_ub": 0.1, "initial_status": {"on_status": 1, "tm": 1.03, "ta": 0.05}}
    ],
    "shunt": [
      {"uid": "sh_00", "bus": "bus_01", "gs": 0.01, "bs": -0.02, "step_lb": 0, "step_ub": 2, "initial_status": {"step": 2}}
    ],
    "simple_dispatchable_device": [
      {"uid": "sd_00", "bus": "bus_00", "device_type": "producer", "startup_cost": 5.0, "shutdown_cost": 6.0, "initial_status": {"on_status": 0, "p": 0.0, "q": 0.0}},
      {"uid": "sd_01", "bus": "bus_01", "device_type": "consumer", "initial_status": {"on_status": 0, "p": 0.4, "q": 0.15}}
    ],
    "dc_line": [
      {"uid": "dc_00", "fr_bus": "bus_00", "to_bus": "bus_01", "pdc_ub": 0.5, "qdc_fr_lb": -0.1, "qdc_fr_ub": 0.2, "qdc_to_lb": -0.15, "qdc_to_ub": 0.25, "initial_status": {"pdc_fr": 0.1, "qdc_fr": 0.02, "qdc_to": -0.03}}
    ],
    "active_zonal_reserve": []
  },
  "time_series_input": {
    "general": {"time_periods": 2, "interval_duration": [1.0, 1.0]},
    "simple_dispatchable_device": [
      {"uid": "sd_00", "p_lb": [0.1, 0.2], "p_ub": [1.0, 0.8], "q_lb": [-0.2, -0.1], "q_ub": [0.4, 0.3], "cost": [[[1000.0, 0.1], [1200.0, 0.9]], [[900.0, 0.2], [1100.0, 0.6]]]},
      {"uid": "sd_01", "p_lb": [0.0, 0.0], "p_ub": [0.4, 0.3], "q_lb": [-0.2, -0.2], "q_ub": [0.2, 0.2], "cost": [[[1000.0, 0.4]], [[1000.0, 0.3]]]}
    ]
  },
  "reliability": {"contingency": []}
}"#;

const SURGE_TINY: &str = r#"{
  "format": "surge-json",
  "schema_version": "0.1.0",
  "meta": {"producer": "surge", "profile": "network"},
  "network": {
    "name": "surge-tiny",
    "base_mva": 100.0,
    "freq_hz": 50.0,
    "buses": [
      {"number": 1, "name": "slack", "bus_type": "Slack", "base_kv": 230.0, "voltage_magnitude_pu": 1.01, "voltage_angle_rad": 0.1, "voltage_min_pu": 0.9, "voltage_max_pu": 1.1, "area": 1, "zone": 1},
      {"number": 2, "name": "load", "bus_type": "PQ", "base_kv": 115.0, "voltage_magnitude_pu": 0.99, "voltage_angle_rad": -0.05, "voltage_min_pu": 0.92, "voltage_max_pu": 1.08, "area": 1, "zone": 2, "shunt_conductance_mw": 1.0, "shunt_susceptance_mvar": -2.0}
    ],
    "loads": [
      {"id": "load_1", "bus": 2, "active_power_demand_mw": 10.0, "reactive_power_demand_mvar": 5.0, "in_service": true, "zip_p_impedance_frac": 0.3, "zip_p_current_frac": 0.2, "zip_p_power_frac": 0.5, "zip_q_impedance_frac": 0.4, "zip_q_current_frac": 0.2, "zip_q_power_frac": 0.4}
    ],
    "fixed_shunts": [
      {"id": "shunt_1", "bus": 2, "g_mw": 0.5, "b_mvar": -1.5, "in_service": true}
    ],
    "branches": [
      {"from_bus": 1, "to_bus": 2, "branch_type": "Line", "r": 0.01, "x": 0.1, "b": 0.07, "g_shunt_from": 0.001, "b_shunt_from": 0.002, "g_shunt_to": 0.003, "b_shunt_to": 0.004, "rating_a_mva": 100.0, "rating_b_mva": 110.0, "rating_c_mva": 120.0, "current_rating_a": 500.0, "current_rating_b": 600.0, "current_rating_c": 700.0, "tap": 1.0, "phase_shift_rad": 0.0, "angle_diff_min_rad": -0.5, "angle_diff_max_rad": 0.5, "pf_mw": 1.0, "qf_mvar": 0.5, "pt_mw": -0.9, "qt_mvar": -0.4, "in_service": true}
    ],
    "generators": [
      {"id": "gen_1", "bus": 1, "reg_bus": 2, "p": 50.0, "q": 5.0, "pmax": 80.0, "pmin": 10.0, "qmax": 30.0, "qmin": -20.0, "voltage_setpoint_pu": 1.02, "machine_base_mva": 100.0, "in_service": true, "cost": {"Polynomial": {"coeffs": [0.01, 2.0, 0.0], "startup": 3.0, "shutdown": 4.0}}},
      {"id": "storage_1", "bus": 2, "p": -3.0, "q": 1.0, "pmax": 10.0, "pmin": -12.0, "qmax": 5.0, "qmin": -5.0, "voltage_setpoint_pu": 1.0, "machine_base_mva": 12.0, "in_service": true, "storage": {"energy_capacity_mwh": 40.0, "soc_initial_mwh": 20.0, "charge_efficiency": 0.9, "discharge_efficiency": 0.92, "current_rating": 300.0}}
    ],
    "hvdc": {
      "links": [
        {"technology": "lcc", "mode": "PowerControl", "scheduled_setpoint": 25.0, "p_dc_min_mw": 0.0, "p_dc_max_mw": 50.0, "rectifier": {"bus": 1, "in_service": true, "ac_setpoint": 1.0, "q_min_mvar": -5.0, "q_max_mvar": 6.0}, "inverter": {"bus": 2, "in_service": true, "ac_setpoint": 0.99, "q_min_mvar": -4.0, "q_max_mvar": 5.0}}
      ]
    }
  }
}"#;

fn audit_bus(id: usize, kind: BusType) -> Bus {
    Bus::new(BusId(id), kind, 230.0)
}

fn rich_audit_network() -> BalancedNetwork {
    let mut net = BalancedNetwork::in_memory(
        "rich-audit",
        100.0,
        vec![audit_bus(1, BusType::Ref), audit_bus(2, BusType::Pq)],
        Vec::new(),
    );
    let mut load = Load::new(BusId(2), 10.0, 5.0);
    load.voltage_model = Some(LoadVoltageModel::Zip {
        p_constant_power: 5.0,
        q_constant_power: 2.0,
        p_constant_current: 2.0,
        q_constant_current: 1.0,
        p_constant_impedance: 3.0,
        q_constant_impedance: 2.0,
        v_nom: None,
        load_type: None,
        scaling: None,
    });
    net.loads_mut().push(load);
    let mut branch = Branch::new(BusId(1), BusId(2), 0.01, 0.1);
    branch.charging = Some(BranchCharging::new(0.01, 0.02, 0.0, 0.05));
    branch.rate_a = 100.0;
    branch
        .rating_sets
        .push(BranchRatingSet::new("RATE4", 125.0));
    branch.current_ratings = Some(BranchCurrentRatings::new(500.0, 600.0, 700.0));
    branch.solution = Some(BranchSolution::new(1.0, 0.5, -0.9, -0.4));
    net.branches_mut().push(branch);
    net
}

fn terminal_projection_network() -> BalancedNetwork {
    let mut net = BalancedNetwork::in_memory(
        "terminal-projection",
        100.0,
        vec![audit_bus(1, BusType::Ref), audit_bus(2, BusType::Pq)],
        Vec::new(),
    );
    let mut branch = Branch::new(BusId(1), BusId(2), 0.01, 0.1);
    branch.charging = Some(BranchCharging::new(0.01, 0.02, 0.03, 0.05));
    branch.rate_a = 100.0;
    net.branches_mut().push(branch);
    net
}

fn has_warning(warnings: &[String], needle: &str) -> bool {
    warnings.iter().any(|w| w.contains(needle))
}

#[test]
fn canonical_api_names_parse_and_convert() {
    let path = data("case14.m");
    let src = std::fs::read_to_string(&path).unwrap();
    let parsed = parse_file(&path, None).unwrap();
    let net = parsed.network.clone();

    assert_eq!(
        "powermodels-json".parse::<TargetFormat>().unwrap(),
        TargetFormat::PowerModelsJson
    );
    assert_eq!(TargetFormat::Psse { rev: 33 }.to_string(), "psse");
    assert_eq!(parsed.emit(TargetFormat::Matpower).unwrap().text, src);

    let pm = emit_value(&net, TargetFormat::PowerModelsJson).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&pm.text).unwrap()["name"],
        "case14"
    );

    let same = parse_file_and_emit(&path, TargetFormat::Matpower, None).unwrap();
    assert_eq!(same.text, src);
    assert_eq!(same.render_diagnostics(), [] as [std::string::String; 0]);
}

#[test]
#[allow(clippy::too_many_lines)]
fn rich_writer_warnings_cover_simple_formats() {
    let net = rich_audit_network();

    let matpower = emit_value(&net, TargetFormat::Matpower).unwrap();
    assert!(has_warning(
        &matpower.render_diagnostics(),
        "branch terminal admittance"
    ));
    assert!(has_warning(
        &matpower.render_diagnostics(),
        "branch current rating"
    ));
    assert!(has_warning(
        &matpower.render_diagnostics(),
        "branch 1 (1 to 2) rating set RATE4=125"
    ));
    // Every branch states a solution, so the branch matrix takes MATPOWER's
    // solved flow columns.
    assert!(!has_warning(
        &matpower.render_diagnostics(),
        "branch solution value"
    ));
    let back = parse_str(&matpower.text, "matpower").unwrap().network;
    assert_eq!(back.branches()[0].solution, net.branches()[0].solution);
    assert!(has_warning(
        &matpower.render_diagnostics(),
        "voltage dependent load model"
    ));

    let pm = emit_powermodels_json(&net);
    assert!(has_warning(
        &pm.render_diagnostics(),
        "voltage dependent load model"
    ));
    // A hand-built rating carries no source current base.
    assert!(has_warning(
        &pm.render_diagnostics(),
        "branch current rating"
    ));
    let json: Value = serde_json::from_str(&pm.text).unwrap();
    assert!(json["branch"]["1"].get("c_rating_a").is_none());
    // PowerModels carries the named rating sets as the PowerIO `rating_sets`
    // extension key.
    assert!(!has_warning(&pm.render_diagnostics(), "rating set"));
    assert!(!has_warning(
        &pm.render_diagnostics(),
        "branch solution value"
    ));

    let egret = emit_egret_json(&net);
    assert!(has_warning(
        &egret.render_diagnostics(),
        "branch terminal admittance"
    ));
    assert!(has_warning(
        &egret.render_diagnostics(),
        "branch current rating"
    ));
    assert!(!has_warning(&egret.render_diagnostics(), "rating set"));
    assert!(!has_warning(
        &egret.render_diagnostics(),
        "branch solution value"
    ));
    assert!(has_warning(
        &egret.render_diagnostics(),
        "voltage dependent load model"
    ));

    let powerworld = emit_powerworld(&net);
    assert!(has_warning(
        &powerworld.render_diagnostics(),
        "branch terminal admittance"
    ));
    assert!(has_warning(
        &powerworld.render_diagnostics(),
        "branch current rating"
    ));
    assert!(has_warning(
        &powerworld.render_diagnostics(),
        "rating set RATE4=125"
    ));
    assert!(has_warning(
        &powerworld.render_diagnostics(),
        "branch solution value"
    ));
    assert!(has_warning(
        &powerworld.render_diagnostics(),
        "voltage dependent load model"
    ));

    let psse = emit_psse(&net);
    assert!(!has_warning(
        &psse.render_diagnostics(),
        "branch terminal admittance"
    ));
    assert!(has_warning(
        &psse.render_diagnostics(),
        "branch current rating"
    ));
    assert!(has_warning(
        &psse.render_diagnostics(),
        "rating set RATE4=125"
    ));
    assert!(has_warning(
        &psse.render_diagnostics(),
        "branch solution value"
    ));

    let pslf = emit_pslf(&net);
    assert!(has_warning(
        &pslf.render_diagnostics(),
        "branch terminal admittance"
    ));
    assert!(has_warning(
        &pslf.render_diagnostics(),
        "branch current rating"
    ));
    assert!(has_warning(
        &pslf.render_diagnostics(),
        "rating set RATE4=125"
    ));
    assert!(has_warning(
        &pslf.render_diagnostics(),
        "branch solution value"
    ));
}

#[test]
fn extra_branch_rating_sets_survive_serde_round_trip() {
    let net = rich_audit_network();

    let back = serde_round_trip(&net);

    assert_eq!(back.branches()[0].rating_sets.len(), 1);
    assert_eq!(back.branches()[0].rating_sets[0].name, "RATE4");
    assert!((back.branches()[0].rating_sets[0].rate_mva - 125.0).abs() < 1e-12);
}

#[test]
fn writers_without_a_bus_area_field_report_membership_loss() {
    let mut net = rich_audit_network();
    net.areas_mut().push(Area::new(7));

    let pandapower = emit_pandapower_json(&net);
    assert!(has_warning(
        &pandapower.render_diagnostics(),
        "writes neither an area table nor a bus area number"
    ));

    let out = tmp_dir("area-membership-pypsa");
    let pypsa = emit_pypsa_csv_folder(&net, &out).unwrap();
    assert!(has_warning(
        &pypsa.render_diagnostics(),
        "writes neither an area table nor a bus area number"
    ));
}

#[test]
fn terminal_charging_projection_feeds_legacy_writer_b_fields() {
    let net = terminal_projection_network();
    let want_b = 0.07;

    let matpower = emit_value(&net, TargetFormat::Matpower).unwrap();
    assert!(has_warning(
        &matpower.render_diagnostics(),
        "total susceptance"
    ));
    let back = parse_matpower(&matpower.text).unwrap();
    close(back.branches()[0].b, want_b);

    let egret = emit_egret_json(&net);
    assert!(has_warning(
        &egret.render_diagnostics(),
        "total susceptance"
    ));
    let egret_json: Value = serde_json::from_str(&egret.text).unwrap();
    close(
        egret_json["elements"]["branch"]["1"]["charging_susceptance"]
            .as_f64()
            .unwrap(),
        want_b,
    );

    let powerworld = emit_powerworld(&net);
    assert!(has_warning(
        &powerworld.render_diagnostics(),
        "total susceptance"
    ));
    let back = parse_powerworld(&powerworld.text).unwrap();
    close(back.branches()[0].b, want_b);

    let pslf = emit_pslf(&net);
    assert!(has_warning(&pslf.render_diagnostics(), "total susceptance"));
    let back = parse_pslf(&pslf.text).unwrap();
    close(back.branches()[0].b, want_b);
}

#[derive(Debug, PartialEq)]
struct Core {
    buses: usize,
    branches: usize,
    gens: usize,
    loads: usize,
    shunts: usize,
    load_p: i64,
    load_q: i64,
    shunt_g: i64,
    shunt_b: i64,
    gen_p: i64,
    branch_r: i64,
    branch_x: i64,
    branch_b: i64,
    base_mva: i64,
}

fn core(net: &BalancedNetwork) -> Core {
    let r = |x: f64| (x * 1e6).round() as i64;
    Core {
        buses: net.buses().len(),
        branches: net.branches().len(),
        gens: net.generators().len(),
        loads: net.loads().len(),
        shunts: net.shunts().len(),
        load_p: r(net.loads().iter().map(|l| l.p).sum()),
        load_q: r(net.loads().iter().map(|l| l.q).sum()),
        shunt_g: r(net.shunts().iter().map(|s| s.g).sum()),
        shunt_b: r(net.shunts().iter().map(|s| s.b).sum()),
        gen_p: r(net.generators().iter().map(|g| g.pg).sum()),
        branch_r: r(net.branches().iter().map(|b| b.r).sum()),
        branch_x: r(net.branches().iter().map(|b| b.x).sum()),
        branch_b: r(net.branches().iter().map(|b| b.b).sum()),
        base_mva: r(net.base_mva()),
    }
}

#[test]
fn pandapower_json_round_trips_core_and_echoes_source() {
    let net = parse_matpower_file(data("case9.m")).unwrap();
    let conv = emit_value(&net, TargetFormat::PandapowerJson).unwrap();
    assert!(
        !conv
            .render_diagnostics()
            .iter()
            .any(|w| w.contains("dcline")),
        "case9 has no dclines, got warnings: {:?}",
        conv.render_diagnostics()
    );
    let reparsed = parse_str(&conv.text, "pandapower-json").unwrap();
    let back = reparsed.network.clone();
    assert_eq!(back.source_format(), SourceFormat::PandapowerJson);
    assert_eq!(core(&back), core(&net));
    assert_eq!(
        reparsed.emit(TargetFormat::PandapowerJson).unwrap().text,
        conv.text
    );

    let inferred_path = tmp_path("case9-pandapower-json", "json");
    std::fs::write(&inferred_path, &conv.text).unwrap();
    let inferred = parse_file(&inferred_path, None).unwrap().network;
    assert_eq!(inferred.source_format(), SourceFormat::PandapowerJson);
}

/// A PyPSA `PQ` generator and a pandapower static generator sit on PQ buses,
/// which PowerModels.jl's `correct_bus_types!` makes PV on `parse_file`. The
/// PowerModels writer keeps the stated type and names the bus.
#[test]
fn powermodels_reports_pq_buses_powermodels_jl_makes_pv() {
    for (fixture, bus) in [("pypsa/example", "3"), ("pandapower/example.json", "7")] {
        let net = parse_file(data(fixture), None).unwrap().network;
        let pm = emit_value(&net, TargetFormat::PowerModelsJson).unwrap();
        let retyped: Vec<_> = pm
            .diagnostics
            .iter()
            .filter(|d| d.code() == "EMIT.POWERMODELS.BUS_RETYPED")
            .map(powerio_tx::Diagnostic::message)
            .collect();
        assert_eq!(retyped.len(), 1, "{fixture}: {:?}", pm.render_diagnostics());
        assert!(
            retyped[0].starts_with(&format!(
                "1 PQ bus(es) with an in-service generator (bus {bus})"
            )),
            "{fixture}: {retyped:?}"
        );
        let doc: Value = serde_json::from_str(&pm.text).unwrap();
        assert_eq!(doc["bus"][bus]["bus_type"], 1, "{fixture}");
    }
}

#[test]
fn pypsa_csv_folder_round_trips_core() {
    let net = parse_matpower_file(data("case9.m")).unwrap();
    let out = tmp_dir("case9-pypsa-csv");
    let written = emit_pypsa_csv_folder(&net, &out).unwrap();
    let names: std::collections::BTreeSet<_> = written
        .files
        .iter()
        .filter_map(|p| p.file_name().and_then(|s| s.to_str()))
        .collect();
    for expected in [
        "network.csv",
        "snapshots.csv",
        "buses.csv",
        "generators.csv",
        "loads.csv",
        "lines.csv",
    ] {
        assert!(names.contains(expected), "missing {expected} in {names:?}");
    }
    let back = read_pypsa_csv_folder(&out).unwrap().network;
    assert_eq!(back.source_format(), SourceFormat::PypsaCsv);
    assert_eq!(core(&back), core(&net));
}

#[test]
fn pypsa_csv_folder_preserves_nonnumeric_bus_names() {
    let dir = tmp_dir("pypsa-nonnumeric-buses");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("network.csv"), "name,srid\nnamed,4326\n").unwrap();
    std::fs::write(dir.join("snapshots.csv"), ",snapshot\n0,now\n").unwrap();
    std::fs::write(
        dir.join("buses.csv"),
        "name,v_nom,v_mag_pu_set,v_mag_pu_min,v_mag_pu_max\nalpha,110.0,1.0,0.9,1.1\nbeta,110.0,1.0,0.9,1.1\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("loads.csv"),
        "name,bus,p_set,q_set\nload_1,beta,5.0,2.0\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("lines.csv"),
        "name,bus0,bus1,r,x,b,s_nom\nline_1,alpha,beta,12.1,24.2,0.0001,100.0\n",
    )
    .unwrap();

    let net = read_pypsa_csv_folder(&dir).unwrap().network;
    assert_eq!(net.buses()[0].id, BusId(1));
    assert_eq!(net.buses()[0].name.as_deref(), Some("alpha"));
    assert_eq!(net.buses()[1].id, BusId(2));
    assert_eq!(net.buses()[1].name.as_deref(), Some("beta"));
    assert_eq!(net.loads()[0].bus, BusId(2));
    assert_eq!(net.branches()[0].from, BusId(1));
    assert_eq!(net.branches()[0].to, BusId(2));
}

#[test]
#[allow(clippy::float_cmp)]
fn pypsa_csv_folder_reads_storage_units() {
    let dir = tmp_dir("pypsa-storage-units");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("network.csv"), "name,srid\nstorage,4326\n").unwrap();
    std::fs::write(
        dir.join("buses.csv"),
        "name,v_nom,v_mag_pu_set,v_mag_pu_min,v_mag_pu_max\n1,110.0,1.0,0.9,1.1\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("storage_units.csv"),
        "name,bus,p_nom,max_hours,efficiency_store,efficiency_dispatch,p_set,q_set,state_of_charge_initial,active\nstorage_1,1,25.0,4.0,0.91,0.92,3.0,1.5,20.0,false\n",
    )
    .unwrap();

    let net = read_pypsa_csv_folder(&dir).unwrap().network;
    assert_eq!(net.storage().len(), 1);
    let st = &net.storage()[0];
    assert_eq!(st.bus, BusId(1));
    assert_eq!(st.energy_rating, 100.0);
    assert_eq!(st.charge_rating, 25.0);
    assert_eq!(st.discharge_rating, 25.0);
    assert_eq!(st.charge_efficiency, 0.91);
    assert_eq!(st.discharge_efficiency, 0.92);
    // PyPSA p_set 3 discharges 3 MW. Storage ps is positive when charging.
    assert_eq!(st.ps, -3.0);
    assert_eq!(st.qs, -1.5);
    assert_eq!(st.energy, 20.0);
    assert!(!st.in_service);
}

/// Build a minimal pandapower JSON net: a `_object` map of split-orient frames
/// (each frame's payload JSON-string-encoded the way pandas writes them).
fn pp_json(tables: &[(&str, Value)]) -> String {
    let mut object = serde_json::Map::new();
    object.insert("sn_mva".into(), serde_json::json!(100.0));
    for (name, payload) in tables {
        object.insert(
            (*name).into(),
            serde_json::json!({ "_object": payload.to_string() }),
        );
    }
    serde_json::json!({ "_class": "pandapowerNet", "_object": object }).to_string()
}

fn pp_frame(columns: &[&str], index: &[usize], data: &Value) -> Value {
    serde_json::json!({ "columns": columns, "index": index, "data": data })
}

#[test]
fn pandapower_json_rejects_malformed_input() {
    let err = |text: &str| parse_str(text, "pandapower-json").unwrap_err().to_string();

    assert!(err(r#"{"_class":"NotANet","_object":{}}"#).contains("_class"));
    assert!(err(r#"{"_class":"pandapowerNet"}"#).contains("_object"));
    assert!(err(r#"{"_class":"pandapowerNet","_object":{}}"#).contains("bus"));
    // A frame whose `_object` payload is not valid JSON.
    assert!(
        err(r#"{"_class":"pandapowerNet","_object":{"bus":{"_object":"not json"}}}"#)
            .contains("bus")
    );

    // A load referencing a bus the bus table doesn't have.
    let dangling = pp_json(&[
        (
            "bus",
            pp_frame(&["vn_kv"], &[1], &serde_json::json!([[110.0]])),
        ),
        (
            "load",
            pp_frame(
                &["bus", "p_mw", "q_mvar"],
                &[1],
                &serde_json::json!([[7, 5.0, 2.0]]),
            ),
        ),
    ]);
    assert!(parse_str(&dangling, "pandapower-json").is_err());
}

#[test]
#[allow(clippy::float_cmp)]
fn pandapower_line_rating_sentinel_reads_as_unlimited() {
    let text = pp_json(&[
        (
            "bus",
            pp_frame(&["vn_kv"], &[1, 2], &serde_json::json!([[110.0], [110.0]])),
        ),
        (
            "line",
            pp_frame(
                &[
                    "from_bus",
                    "to_bus",
                    "r_ohm_per_km",
                    "x_ohm_per_km",
                    "length_km",
                    "max_i_ka",
                ],
                &[1, 2],
                &serde_json::json!([[1, 2, 1.0, 10.0, 1.0, 99999.0], [1, 2, 1.0, 10.0, 1.0, 1.0]]),
            ),
        ),
    ]);
    let net = parse_str(&text, "pandapower-json").unwrap().network;
    assert_eq!(
        net.branches()[0].rate_a,
        f64::INFINITY,
        ">= 99999 kA is the unlimited sentinel"
    );
    let want = 110.0 * 3.0_f64.sqrt();
    assert!((net.branches()[1].rate_a - want).abs() < 1e-9);
}

#[test]
#[allow(clippy::float_cmp)]
fn pandapower_writer_keeps_zero_rating_zero() {
    let mut net = parse_matpower_file(data("case9.m")).unwrap();
    net.branches_mut()[0].rate_a = f64::INFINITY;
    let conv = emit_value(&net, TargetFormat::PandapowerJson).unwrap();
    let back = parse_str(&conv.text, "pandapower-json").unwrap().network;
    assert_eq!(back.branches()[0].rate_a, f64::INFINITY);
    assert!(back.branches()[1].rate_a > 0.0, "other ratings survive");
}

#[test]
fn pypsa_csv_folder_requires_buses_csv() {
    let dir = tmp_dir("pypsa-no-buses");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("network.csv"), "name,srid\nempty,4326\n").unwrap();
    let err = read_pypsa_csv_folder(&dir).unwrap_err().to_string();
    assert!(err.contains("buses.csv"), "got: {err}");
}

#[test]
fn pypsa_csv_quoted_fields_round_trip() {
    let mut net = parse_matpower_file(data("case9.m")).unwrap();
    net.buses_mut()[0].name = Some("weird, name\nwith \"newline\"".into());
    let dir = tmp_dir("pypsa-quoted-names");
    emit_pypsa_csv_folder(&net, &dir).unwrap();
    let back = read_pypsa_csv_folder(&dir).unwrap().network;
    assert_eq!(back.buses().len(), net.buses().len());
    assert!(
        back.buses()
            .iter()
            .any(|b| b.name.as_deref() == Some("weird, name\nwith \"newline\"")),
        "quoted name lost: {:?}",
        back.buses().iter().map(|b| &b.name).collect::<Vec<_>>()
    );
}

#[test]
fn parse_file_routes_pypsa_folders() {
    let net = parse_matpower_file(data("case9.m")).unwrap();
    let dir = tmp_dir("pypsa-parse-file-routing");
    emit_pypsa_csv_folder(&net, &dir).unwrap();

    // Explicit format name, including alias spellings. Format IDs are lower
    // case with hyphens; the helper lowercases, so mixed case still lands.
    for alias in ["pypsa", "PyPSA", "pypsa-csv"] {
        let back = parse_file(&dir, Some(alias)).unwrap().network;
        assert_eq!(
            back.source_format(),
            SourceFormat::PypsaCsv,
            "alias {alias}"
        );
    }
    // No format: a directory with network.csv auto-detects as PyPSA.
    let back = parse_file(&dir, None).unwrap().network;
    assert_eq!(back.source_format(), SourceFormat::PypsaCsv);
}

fn tmp_dir(label: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("powerio-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    p
}

fn tmp_path(label: &str, ext: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("powerio-{label}-{}.{}", std::process::id(), ext));
    let _ = std::fs::remove_file(&p);
    p
}

#[test]
fn powermodels_structure_and_split() {
    let case = parse_matpower_file(data("case30.m")).unwrap();
    let conv = emit_powermodels_json(&case);
    assert!(
        conv.render_diagnostics().is_empty(),
        "case30 should convert cleanly: {:?}",
        conv.render_diagnostics()
    );
    let v: Value = serde_json::from_str(&conv.text).unwrap();

    assert_eq!(v["per_unit"], Value::Bool(true));
    assert_eq!(v["source_type"], "matpower");
    // Buses are keyed by their MATPOWER id; loads/shunts are split out of the bus.
    assert_eq!(v["bus"].as_object().unwrap().len(), case.buses().len());
    assert_eq!(
        v["branch"].as_object().unwrap().len(),
        case.branches().len()
    );
    assert_eq!(v["gen"].as_object().unwrap().len(), case.generators().len());

    // A load/shunt exists for each bus that carries demand / a shunt.
    let want_loads = case.loads().len();
    let want_shunts = case.shunts().len();
    assert_eq!(v["load"].as_object().unwrap().len(), want_loads);
    assert_eq!(v["shunt"].as_object().unwrap().len(), want_shunts);
    assert!(want_loads > 0, "case30 has loads");

    // A branch carries split charging and a transformer flag; no bus pd/qd leaks in.
    let b1 = &v["branch"]["1"];
    assert!(b1.get("b_fr").is_some() && b1.get("b_to").is_some());
    assert!(b1.get("transformer").unwrap().is_boolean());
    assert!(v["bus"]["1"].get("pd").is_none(), "bus must not keep pd");

    // A load points back at its bus and carries that bus's demand.
    let load1 = &v["load"]["1"];
    assert!(load1["load_bus"].is_number());
    assert!(load1.get("pd").is_some());
}

#[test]
fn powermodels_preserves_rich_branch_and_switch_fields() {
    let json = r#"{
        "name": "rich",
        "baseMVA": 100.0,
        "per_unit": true,
        "multinetwork": true,
        "bus": {
            "1": {"index": 1, "bus_i": 1, "bus_type": 3, "vm": 1.0, "va": 0.0, "vmax": 1.1, "vmin": 0.9, "base_kv": 230.0},
            "2": {"index": 2, "bus_i": 2, "bus_type": 1, "vm": 1.0, "va": 0.0, "vmax": 1.1, "vmin": 0.9, "base_kv": 230.0}
        },
        "load": {
            "1": {"index": 1, "load_bus": 1, "pd": 0.10, "qd": 0.01, "status": 1},
            "2": {"index": 2, "load_bus": 1, "pd": 0.20, "qd": 0.02, "status": 1}
        },
        "branch": {
            "1": {
                "index": 1, "f_bus": 1, "t_bus": 2, "br_r": 0.01, "br_x": 0.10,
                "g_fr": 0.001, "b_fr": 0.02, "g_to": 0.003, "b_to": 0.04,
                "rate_a": 1.0, "rate_b": 1.1, "rate_c": 1.2,
                "c_rating_a": 500.0, "c_rating_b": 600.0, "c_rating_c": 700.0,
                "tap": 1.0, "shift": 0.0, "transformer": false, "br_status": 1,
                "angmin": -6.283185307179586, "angmax": 6.283185307179586,
                "pf": 0.125, "qf": 0.025, "pt": -0.120, "qt": -0.020
            }
        },
        "switch": {
            "1": {
                "index": 1, "f_bus": 1, "t_bus": 2, "state": 1,
                "thermal_rating": 0.75, "current_rating": 9.0,
                "pf": 0.01, "qf": 0.02, "pt": -0.01, "qt": -0.02
            }
        },
        "gen": {}, "shunt": {}, "storage": {}, "dcline": {}
    }"#;

    let parsed = parse_str(json, "powermodels").unwrap();
    assert!(
        parsed
            .render_diagnostics()
            .iter()
            .any(|w| w.contains("multinetwork=true")),
        "expected multinetwork warning, got {:?}",
        parsed.render_diagnostics()
    );
    let net = parsed.network.clone();
    assert_eq!(net.loads().len(), 2);
    assert_eq!(net.loads()[0].bus, BusId(1));
    assert_eq!(net.loads()[1].bus, BusId(1));

    let br = &net.branches()[0];
    let charging = br.calc_terminal_charging();
    assert!((charging.g_fr - 0.001).abs() < 1e-12);
    assert!((charging.b_fr - 0.02).abs() < 1e-12);
    assert!((charging.g_to - 0.003).abs() < 1e-12);
    assert!((charging.b_to - 0.04).abs() < 1e-12);
    assert!((br.b - 0.06).abs() < 1e-12);
    assert!((br.current_ratings.unwrap().c_rating_b - 600.0).abs() < 1e-12);
    assert!((br.solution.unwrap().pf - 12.5).abs() < 1e-12);

    let sw = &net.switches()[0];
    assert!(sw.closed);
    assert_eq!(sw.thermal_rating, Some(75.0));
    assert_eq!(sw.current_rating, Some(9.0));
    assert_eq!(sw.pf, Some(1.0));

    let out: Value = serde_json::from_str(&emit_powermodels_json(&net).text).unwrap();
    assert_eq!(out["branch"]["1"]["g_fr"], 0.001);
    assert_eq!(out["branch"]["1"]["b_to"], 0.04);
    assert_eq!(out["branch"]["1"]["c_rating_c"], 700.0);
    assert_eq!(out["branch"]["1"]["pf"], 0.125);
    assert_eq!(out["switch"]["1"]["thermal_rating"], 0.75);

    let matpower = emit_value(&net, TargetFormat::Matpower).unwrap();
    assert!(
        matpower
            .render_diagnostics()
            .iter()
            .any(|w| w.contains("terminal admittance")),
        "expected MATPOWER terminal admittance warning, got {:?}",
        matpower.render_diagnostics()
    );
}

#[test]
fn rich_powermodels_typed_fields_survive_round_trip() {
    let json = r#"{
        "name": "rich-all",
        "baseMVA": 100.0,
        "per_unit": false,
        "bus": {
            "1": {"index": 1, "bus_i": 1, "bus_type": 3, "vm": 1.0, "va": 0.0, "vmax": 1.1, "vmin": 0.9, "base_kv": 230.0},
            "2": {"index": 2, "bus_i": 2, "bus_type": 1, "vm": 1.0, "va": 0.0, "vmax": 1.1, "vmin": 0.9, "base_kv": 230.0}
        },
        "load": {
            "1": {"index": 1, "load_bus": 1, "pd": 10.0, "qd": 1.0, "status": 1},
            "2": {"index": 2, "load_bus": 1, "pd": 20.0, "qd": 2.0, "status": 1}
        },
        "branch": {
            "1": {
                "index": 1, "f_bus": 1, "t_bus": 2, "br_r": 0.01, "br_x": 0.10,
                "g_fr": 0.001, "b_fr": 0.02, "g_to": 0.003, "b_to": 0.04,
                "rate_a": 100.0, "rate_b": 110.0, "rate_c": 120.0,
                "c_rating_a": 500.0, "c_rating_b": 600.0, "c_rating_c": 700.0,
                "tap": 1.0, "shift": 0.0, "transformer": false, "br_status": 1,
                "angmin": -6.283185307179586, "angmax": 6.283185307179586,
                "pf": 12.5, "qf": 2.5, "pt": -12.0, "qt": -2.0
            }
        },
        "switch": {
            "1": {
                "index": 1, "f_bus": 1, "t_bus": 2, "state": 1,
                "thermal_rating": 75.0, "current_rating": 9.0,
                "pf": 1.0, "qf": 2.0, "pt": -1.0, "qt": -2.0
            }
        },
        "storage": {
            "1": {
                "index": 1, "storage_bus": 1, "ps": 0.5, "qs": 0.25,
                "energy": 10.0, "energy_rating": 60.0,
                "charge_rating": 30.0, "discharge_rating": 30.0,
                "charge_efficiency": 0.9, "discharge_efficiency": 0.91,
                "thermal_rating": 30.0, "current_rating": 4.2,
                "qmin": -10.0, "qmax": 10.0, "r": 0.0, "x": 0.0,
                "p_loss": 0.0, "q_loss": 0.0, "status": 1
            }
        },
        "dcline": {
            "1": {
                "index": 1, "f_bus": 1, "t_bus": 2, "br_status": 1,
                "pf": 30.0, "pt": -29.0, "qf": -3.0, "qt": 2.0,
                "vf": 1.0, "vt": 1.0,
                "pminf": 0.0, "pmaxf": 50.0, "pmint": -49.5, "pmaxt": 0.5,
                "mp_pmin": 0.0, "mp_pmax": 50.0,
                "qminf": -10.0, "qmaxf": 10.0, "qmint": -11.0, "qmaxt": 11.0,
                "loss0": 0.5, "loss1": 0.01,
                "model": 2, "startup": 0.0, "shutdown": 0.0, "ncost": 3,
                "cost": [0.02, 3.0, 10.0]
            }
        },
        "gen": {}, "shunt": {}
    }"#;

    let net = parse_powermodels_json(json).unwrap();
    assert_eq!(
        net.loads().len(),
        2,
        "multiple loads per bus are first class"
    );
    assert!(net.loads().iter().all(|l| l.bus == BusId(1)));

    let br = &net.branches()[0];
    let charging = br.calc_terminal_charging();
    close(charging.g_fr, 0.001);
    close(charging.b_to, 0.04);
    close(br.current_ratings.unwrap().c_rating_c, 700.0);
    close(br.solution.unwrap().pf, 12.5);

    let sw = &net.switches()[0];
    assert!(sw.closed);
    close(sw.thermal_rating.unwrap(), 75.0);
    close(sw.current_rating.unwrap(), 9.0);
    close(sw.pf.unwrap(), 1.0);

    let storage = &net.storage()[0];
    close(storage.current_rating.unwrap(), 4.2);

    let cost = net.hvdc()[0].cost.as_ref().expect("HVDC cost is typed");
    for (got, want) in cost.coeffs.iter().zip([0.02, 3.0, 10.0]) {
        close(*got, want);
    }

    let out = emit_powermodels_json(&net);
    assert!(
        out.render_diagnostics()
            .iter()
            .all(|w| w.contains("dcline") || w.contains("storage")),
        "{:?}",
        out.render_diagnostics()
    );
    let back = parse_powermodels_json(&out.text).unwrap();
    assert_eq!(back.loads().len(), 2);
    assert_eq!(back.branches()[0].calc_terminal_charging(), charging);
    // A fresh PowerModels document is per-unit. The mixed source numbers
    // checked above must be divided by the 100 MVA system base exactly once.
    close(back.branches()[0].current_ratings.unwrap().c_rating_c, 7.0);
    close(back.switches()[0].current_rating.unwrap(), 0.09);
    close(back.storage()[0].current_rating.unwrap(), 0.042);
    assert_eq!(
        back.hvdc()[0].cost.as_ref().unwrap().coeffs,
        vec![0.02, 3.0, 10.0]
    );
}

#[test]
fn rich_matpower_terminal_admittance_warning_shape() {
    let base = r#"{
        "name": "mp-charging",
        "baseMVA": 100.0,
        "per_unit": false,
        "bus": {
            "1": {"index": 1, "bus_i": 1, "bus_type": 3, "vm": 1.0, "va": 0.0, "vmax": 1.1, "vmin": 0.9, "base_kv": 230.0},
            "2": {"index": 2, "bus_i": 2, "bus_type": 1, "vm": 1.0, "va": 0.0, "vmax": 1.1, "vmin": 0.9, "base_kv": 230.0}
        },
        "branch": {
            "1": {
                "index": 1, "f_bus": 1, "t_bus": 2, "br_r": 0.01, "br_x": 0.10,
                "g_fr": 0.0, "b_fr": 0.02, "g_to": 0.0, "b_to": 0.02,
                "rate_a": 100.0, "rate_b": 110.0, "rate_c": 120.0,
                "tap": 1.0, "shift": 0.0, "transformer": false, "br_status": 1,
                "angmin": -6.283185307179586, "angmax": 6.283185307179586
            }
        },
        "gen": {}, "load": {}, "shunt": {}, "storage": {}, "switch": {}, "dcline": {}
    }"#;
    let net = parse_powermodels_json(base).unwrap();
    let mp = emit_value(&net, TargetFormat::Matpower).unwrap();
    assert!(
        !mp.render_diagnostics()
            .iter()
            .any(|w| w.contains("terminal admittance")),
        "{:?}",
        mp.render_diagnostics()
    );
    let reread = parse_matpower(&mp.text).unwrap();
    close(reread.branches()[0].b, 0.04);

    let asymmetric = base.replace(
        r#""g_to": 0.0, "b_to": 0.02"#,
        r#""g_to": 0.001, "b_to": 0.03"#,
    );
    let net = parse_powermodels_json(&asymmetric).unwrap();
    let mp = emit_value(&net, TargetFormat::Matpower).unwrap();
    assert!(
        mp.render_diagnostics()
            .iter()
            .any(|w| w.contains("terminal admittance")),
        "{:?}",
        mp.render_diagnostics()
    );
}

#[test]
fn rich_psse_zip_load_model_is_typed() {
    let raw = r"0, 100.00, 35, 0, 1, 60.00 / synthetic
CASE
COMMENT
0 / END OF SYSTEM-WIDE DATA, BEGIN BUS DATA
1,'BUS1        ', 230.0,3,1,1,1,1.0,0.0,1.1,0.9,1.1,0.9
2,'BUS2        ', 230.0,1,1,1,1,1.0,0.0,1.1,0.9,1.1,0.9
0 / END OF BUS DATA, BEGIN LOAD DATA
2,'L1',1,1,1,10.0,3.0,1.0,0.5,2.0,1.5,1,0,1,4.0,2.0,1,'industrial'
0 / END OF LOAD DATA, BEGIN FIXED SHUNT DATA
Q
";
    let net = parse_psse(raw).unwrap();
    assert_eq!(net.loads().len(), 1);
    assert!(net.loads()[0].extras.contains_key("psse_loadtype"));
    let Some(LoadVoltageModel::Zip {
        p_constant_power,
        q_constant_current,
        p_constant_impedance,
        ..
    }) = &net.loads()[0].voltage_model
    else {
        panic!("PSS/E ZIP load pieces were not typed");
    };
    // DGENF 1 nets DGENP 4 and DGENQ 2 out of PL and QL, and YQ 1.5 is
    // capacitive: P = 10 - 4 + 1 + 2 and Q = 3 - 2 + 0.5 - 1.5.
    close(*p_constant_power, 6.0);
    close(*q_constant_current, 0.5);
    close(*p_constant_impedance, 2.0);
    close(net.loads()[0].p, 9.0);
    close(net.loads()[0].q, 0.0);
}

#[test]
fn rich_zip_load_model_writes_to_pslf_components() {
    let raw = r"0, 100.00, 35, 0, 1, 60.00 / synthetic
CASE
COMMENT
0 / END OF SYSTEM-WIDE DATA, BEGIN BUS DATA
1,'BUS1        ', 230.0,3,1,1,1,1.0,0.0,1.1,0.9,1.1,0.9
2,'BUS2        ', 230.0,1,1,1,1,1.0,0.0,1.1,0.9,1.1,0.9
0 / END OF BUS DATA, BEGIN LOAD DATA
2,'L1',1,1,1,10.0,3.0,1.0,0.5,2.0,1.5,1,0,1,0.0,0.0,1
0 / END OF LOAD DATA, BEGIN FIXED SHUNT DATA
Q
";
    let net = parse_psse(raw).unwrap();
    let pslf = emit_pslf(&net);
    assert!(
        !pslf
            .render_diagnostics()
            .iter()
            .any(|w| w.contains("voltage model")),
        "{:?}",
        pslf.render_diagnostics()
    );
    let back = parse_pslf(&pslf.text).unwrap();
    let Some(LoadVoltageModel::Zip {
        p_constant_power,
        p_constant_current,
        p_constant_impedance,
        ..
    }) = &back.loads()[0].voltage_model
    else {
        panic!("PSLF writer flattened typed ZIP components");
    };
    close(*p_constant_power, 10.0);
    close(*p_constant_current, 1.0);
    close(*p_constant_impedance, 2.0);
}

#[test]
fn rich_pandapower_zip_and_terminal_conductance_are_typed() {
    let parsed = parse_str(
        &pp_json(&[
            (
                "bus",
                pp_frame(&["vn_kv"], &[0, 1], &serde_json::json!([[110.0], [110.0]])),
            ),
            (
                "load",
                pp_frame(
                    &[
                        "bus",
                        "p_mw",
                        "q_mvar",
                        "const_z_p_percent",
                        "const_i_p_percent",
                        "const_z_q_percent",
                        "const_i_q_percent",
                    ],
                    &[0],
                    &serde_json::json!([[0, 10.0, 5.0, 20.0, 30.0, 10.0, 40.0]]),
                ),
            ),
            (
                "line",
                pp_frame(
                    &[
                        "from_bus",
                        "to_bus",
                        "length_km",
                        "r_ohm_per_km",
                        "x_ohm_per_km",
                        "c_nf_per_km",
                        "g_us_per_km",
                    ],
                    &[0],
                    &serde_json::json!([[0, 1, 2.0, 0.1, 0.2, 0.0, 3.0]]),
                ),
            ),
        ]),
        "pandapower-json",
    )
    .unwrap();
    assert!(
        parsed.render_diagnostics().is_empty(),
        "{:?}",
        parsed.render_diagnostics()
    );
    let Some(LoadVoltageModel::Zip {
        p_constant_power,
        p_constant_current,
        p_constant_impedance,
        q_constant_power,
        q_constant_current,
        q_constant_impedance,
        ..
    }) = &parsed.network.loads()[0].voltage_model
    else {
        panic!("pandapower ZIP columns were not typed");
    };
    close(*p_constant_impedance, 2.0);
    close(*p_constant_current, 3.0);
    close(*p_constant_power, 5.0);
    close(*q_constant_impedance, 0.5);
    close(*q_constant_current, 2.0);
    close(*q_constant_power, 2.5);
    assert!(
        parsed.network.branches()[0].calc_terminal_charging().g_fr > 0.0,
        "line shunt conductance should be typed terminal admittance"
    );
}

#[test]
// Detecting an explicit tap of exactly 1.0 from the file is the point, so the exact compare is intended.
#[allow(clippy::float_cmp)]
fn powermodels_transformer_flag_tracks_raw_tap() {
    // PowerModels' rule (io/matpower.jl): a branch is a transformer iff its raw tap
    // is nonzero. case57 has branches with an explicit tap of 1.0 — a transformer,
    // even though the effective ratio is 1 — while a pure phase shifter (tap 0,
    // shift ≠ 0) is a line. The writer must emit that same flag.
    let case = parse_matpower_file(data("case57.m")).unwrap();
    let v: Value = serde_json::from_str(&emit_powermodels_json(&case).text).unwrap();
    let any_explicit_tap = case.branches().iter().any(|b| b.tap == 1.0);
    assert!(
        any_explicit_tap,
        "fixture expectation: case57 has an explicit tap=1 branch"
    );
    let xfmr = v["branch"]
        .as_object()
        .unwrap()
        .values()
        .filter(|b| b["transformer"] == Value::Bool(true))
        .count();
    let raw_xfmr = case.branches().iter().filter(|b| b.tap != 0.0).count();
    assert_eq!(xfmr, raw_xfmr);
}

#[test]
fn powermodels_warns_on_non_finite() {
    // pegase carries Inf reactive limits; JSON can't hold ±Inf, so we emit null
    // and must say so rather than fail silently.
    let case = parse_matpower_file(data("case2869pegase.m")).unwrap();
    let conv = emit_powermodels_json(&case);
    let v: Value = serde_json::from_str(&conv.text).unwrap();
    assert!(
        conv.render_diagnostics()
            .iter()
            .any(|w| w.contains("non-finite")),
        "expected a non-finite warning, got: {:?}",
        conv.render_diagnostics()
    );
    assert!(serde_json::to_string(&v).is_ok());
}

#[test]
fn egret_structure() {
    let case = parse_matpower_file(data("case30.m")).unwrap();
    let v: Value = serde_json::from_str(&emit_egret_json(&case).text).unwrap();
    let elements = &v["elements"];
    assert_eq!(
        elements["bus"].as_object().unwrap().len(),
        case.buses().len()
    );
    assert_eq!(
        elements["branch"].as_object().unwrap().len(),
        case.branches().len()
    );
    assert_eq!(
        elements["generator"].as_object().unwrap().len(),
        case.generators().len()
    );
    assert_eq!(v["system"]["baseMVA"], case.base_mva());
    assert!(v["system"].get("reference_bus").is_some());
    // A branch is typed line/transformer and a generator carries a cost curve.
    assert!(elements["branch"]["1"]["branch_type"].is_string());
    let g1 = &elements["generator"]["1"];
    assert_eq!(g1["p_cost"]["data_type"], "cost_curve");
}

#[test]
fn powermodels_json_reader_is_inverse_of_writer() {
    // read→write reproduces powerio's own PowerModels JSON across cases: same keys,
    // same structure, same values — proving the reader captures every field the
    // writer emits. Compared field-by-field with a float tolerance rather than
    // byte-exact, because the per-unit round-trip (÷base on write, ×base on read)
    // is not bit-exact in f64.
    for case in ["case9", "case14", "case30", "case57", "case118"] {
        let net = parse_matpower_file(data(&format!("{case}.m"))).unwrap();
        let json1 = emit_powermodels_json(&net).text;
        let net2 = parse_powermodels_json(&json1).unwrap();
        let json2 = emit_powermodels_json(&net2).text;
        let v1: Value = serde_json::from_str(&json1).unwrap();
        let v2: Value = serde_json::from_str(&json2).unwrap();
        assert!(
            json_approx_eq(&v1, &v2),
            "{case}: PowerModels JSON not stable through read→write"
        );
    }
}

#[test]
fn powermodels_json_same_format_is_byte_exact_echo() {
    // Same-format round-trip echoes the retained source byte-for-byte.
    let net = parse_matpower_file(data("case30.m")).unwrap();
    let json = emit_powermodels_json(&net).text;
    let reparsed = parse_str(&json, "powermodels-json").unwrap();
    assert_eq!(
        reparsed.emit(TargetFormat::PowerModelsJson).unwrap().text,
        json
    );
}

#[test]
// The hub round-trip must preserve base_mva exactly, so the exact compare is the assertion.
#[allow(clippy::float_cmp)]
fn powermodels_json_to_matpower_two_way() {
    // PowerModels JSON in → neutral hub → MATPOWER out. Proves the hub isn't
    // MATPOWER-only on the read side. Source is PowerModels, so the MATPOWER
    // target is canonical (not an echo).
    let orig = parse_matpower_file(data("case30.m")).unwrap();
    let json = emit_powermodels_json(&orig).text;
    let net = parse_powermodels_json(&json).unwrap();
    assert_eq!(
        net.source_format(),
        powerio_tx::SourceFormat::PowerModelsJson
    );

    let reparsed = parse_matpower(&emit_value(&net, TargetFormat::Matpower).unwrap().text).unwrap();
    assert_eq!(reparsed.buses().len(), orig.buses().len());
    assert_eq!(reparsed.branches().len(), orig.branches().len());
    assert_eq!(reparsed.generators().len(), orig.generators().len());
    assert_eq!(reparsed.base_mva(), orig.base_mva());
    // Total demand survives the bus→load split and the fold back onto the bus.
    let load_of = |c: &powerio_tx::BalancedNetwork| c.loads().iter().map(|l| l.p).sum::<f64>();
    assert!((load_of(&orig) - load_of(&reparsed)).abs() < 1e-9);
}

#[test]
fn psse_reads_real_pti_files() {
    // Real PSS/E v33 files from PowerModels' PTI test suite (vendored under
    // tests/data/psse). Validates the reader against third-party input, not just
    // powerio's own round-trip. Value-vs-PowerModels lives in validate_psse.jl.
    let c14 = parse_psse(&std::fs::read_to_string(data("psse/case14.raw")).unwrap()).unwrap();
    assert_eq!(c14.buses().len(), 14);
    assert_eq!(c14.source_format(), SourceFormat::Psse);
    assert!(!c14.branches().is_empty() && !c14.generators().is_empty());

    // case5 carries phase-shifting and 2-winding transformers.
    let c5 = parse_psse(&std::fs::read_to_string(data("psse/case5.raw")).unwrap()).unwrap();
    assert_eq!(c5.buses().len(), 5);
    let transformers = c5.branches().iter().filter(|b| b.is_transformer()).count();
    assert!(transformers > 0, "case5.raw should have transformers");
}

/// Every [`powerio_tx::Hvdc`] value survived a write and re-read of `format`.
///
/// Endpoint identity alone would pass while a power or limit field silently
/// changed, which is what a lossless mapping has to rule out.
fn assert_hvdc_survives(before: &BalancedNetwork, after: &BalancedNetwork, format: &str) {
    assert_eq!(
        after.hvdc().len(),
        before.hvdc().len(),
        "{format} dcline count"
    );
    for (i, (a, b)) in before.hvdc().iter().zip(after.hvdc()).enumerate() {
        assert_eq!((b.from, b.to), (a.from, a.to), "{format} dcline {i} buses");
        assert_eq!(b.in_service, a.in_service, "{format} dcline {i} status");
        for (field, x, y) in [
            ("pf", a.pf, b.pf),
            ("pt", a.pt, b.pt),
            ("qf", a.qf, b.qf),
            ("qt", a.qt, b.qt),
            ("vf", a.vf, b.vf),
            ("vt", a.vt, b.vt),
            ("pmin", a.pmin, b.pmin),
            ("pmax", a.pmax, b.pmax),
            ("qminf", a.qminf, b.qminf),
            ("qmaxf", a.qmaxf, b.qmaxf),
            ("qmint", a.qmint, b.qmint),
            ("qmaxt", a.qmaxt, b.qmaxt),
            ("loss0", a.loss0, b.loss0),
            ("loss1", a.loss1, b.loss1),
        ] {
            assert!(
                (x - y).abs() < 1e-9,
                "{format} dcline {i} {field} changed: {x} != {y}"
            );
        }
    }
}

#[test]
fn hvdc_converts_and_round_trips() {
    // t_case9_dcline.m carries HVDC dclines. PowerModels JSON, egret JSON, and
    // PSS/E round-trip them (PSS/E as two-terminal DC); PowerWorld and the
    // canonical MATPOWER writer drop them with a warning.
    let net = parse_matpower_file(data("t_case9_dcline.m")).unwrap();
    assert!(!net.hvdc().is_empty(), "fixture should have dclines");

    let pm = emit_powermodels_json(&net);
    assert!(
        !pm.render_diagnostics().iter().any(|w| w.contains("dcline")),
        "every Hvdc field has a PowerModels slot, so nothing to warn about: {:?}",
        pm.render_diagnostics()
    );
    let back = parse_powermodels_json(&pm.text).unwrap();
    assert_hvdc_survives(&net, &back, "PowerModels JSON");

    // egret `dc_branch` states the same fields the MATPOWER dcline row does.
    // The usage cost (from `mpc.dclinecost`, stated on dcline 5 -> 9 alone)
    // rides along as the PowerIO `p_cost` extension key, which egret ignores.
    let egret = emit_egret_json(&net);
    assert!(
        !egret
            .render_diagnostics()
            .iter()
            .any(|w| w.contains("dcline")),
        "egret dc_branch carries every dcline field: {:?}",
        egret.render_diagnostics()
    );
    let from_egret = parse_str(&egret.text, "egret-json").unwrap().network;
    assert_hvdc_survives(&net, &from_egret, "egret JSON");
    assert!(net.hvdc().iter().any(|dc| dc.cost.is_some()));
    for (a, b) in net.hvdc().iter().zip(from_egret.hvdc()) {
        assert_eq!(b.cost, a.cost, "egret JSON dcline cost");
    }

    // PSS/E writes the dclines as two-terminal DC records; the endpoints and
    // power setpoint survive a re-read, with the converter detail defaulted.
    let psse = emit_psse(&net);
    let from_psse = parse_psse(&psse.text).unwrap();
    assert_eq!(
        from_psse.hvdc().len(),
        net.hvdc().len(),
        "PSS/E keeps the dclines"
    );
    assert_eq!(from_psse.hvdc()[0].from, net.hvdc()[0].from);
    assert_eq!(from_psse.hvdc()[0].to, net.hvdc()[0].to);
    assert!(
        psse.render_diagnostics()
            .iter()
            .any(|w| w.contains("converter detail")),
        "PSS/E should note the defaulted converter detail, got {:?}",
        psse.render_diagnostics()
    );

    let pw = emit_powerworld(&net);
    assert!(
        pw.render_diagnostics().iter().any(|w| w.contains("dcline")),
        "expected a dropped-dcline warning, got {:?}",
        pw.render_diagnostics()
    );

    // Cross-format → MATPOWER writes the same `mpc.dcline`/`mpc.dclinecost`
    // blocks the reader reads. `net` itself is MATPOWER-sourced, so write_as
    // would echo its source; convert through PowerModels first to reach the
    // canonical MATPOWER path with HVDC still present.
    assert_eq!(back.source_format(), SourceFormat::PowerModelsJson);
    let to_mp = emit_value(&back, TargetFormat::Matpower).unwrap();
    assert!(
        !to_mp
            .render_diagnostics()
            .iter()
            .any(|w| w.contains("dcline")),
        "the canonical writer emits `mpc.dcline`, nothing to warn about: {:?}",
        to_mp.render_diagnostics()
    );
    let from_mp = parse_str(&to_mp.text, "matpower").unwrap().network;
    assert_hvdc_survives(&net, &from_mp, "canonical MATPOWER .m");
    // The usage cost rides `mpc.dclinecost`: stated on dcline 5 -> 9 only, and
    // the zero padding rows on the other three read back as no cost.
    let costs: Vec<_> = from_mp.hvdc().iter().map(|d| d.cost.is_some()).collect();
    assert_eq!(costs, [false, false, false, true]);
    let cost = from_mp.hvdc()[3].cost.as_ref().unwrap();
    assert_eq!((cost.model, cost.ncost), (2, 2));
    assert_eq!(cost.coeffs, [7.3, 0.0]);
}

#[test]
fn hvdc_round_trips_through_pslf() {
    // A MATPOWER case with dclines converts to PSLF as `dc converter` + `dc line`
    // records, and a re-read recovers the AC terminals, power setpoints, and
    // status. (PSLF keeps the AC converters separate from the DC line; the writer
    // synthesizes the DC bus join keys.)
    let net = parse_matpower_file(data("t_case9_dcline.m")).unwrap();
    assert!(!net.hvdc().is_empty(), "fixture should have dclines");

    let pslf = emit_pslf(&net);
    // The writer zeroes every converter field the model does not carry, and the
    // reader reads that shape as "nothing stated": its own output must come
    // back without the retained-control-fields warning. A real GE export with
    // firing angles or taps still gets it (pinned in the pslf unit tests).
    let back_warnings = parse_str(&pslf.text, "pslf").unwrap().render_diagnostics();
    assert!(
        !back_warnings
            .iter()
            .any(|w| w.contains("unsupported control fields")),
        "no retained-only data in powerio-written dc records: {back_warnings:?}"
    );
    assert!(
        !pslf
            .render_diagnostics()
            .iter()
            .any(|w| w.contains("dcline")),
        "HVDC is now written, not dropped: {:?}",
        pslf.render_diagnostics()
    );
    let back = parse_pslf(&pslf.text).unwrap();
    assert_eq!(back.hvdc().len(), net.hvdc().len(), "every dcline survives");
    for (a, b) in net.hvdc().iter().zip(back.hvdc()) {
        assert_eq!(b.from, a.from);
        assert_eq!(b.to, a.to);
        assert_eq!(b.in_service, a.in_service);
        assert!(
            (b.pf - a.pf).abs() < 1e-6,
            "pf changed: {} != {}",
            a.pf,
            b.pf
        );
        assert!(
            (b.pt - a.pt).abs() < 1e-6,
            "pt changed: {} != {}",
            a.pt,
            b.pt
        );
        assert!(
            (b.qf - a.qf).abs() < 1e-6,
            "qf changed: {} != {}",
            a.qf,
            b.qf
        );
        assert!(
            (b.qt - a.qt).abs() < 1e-6,
            "qt changed: {} != {}",
            a.qt,
            b.qt
        );
    }
}

#[test]
fn surge_hvdc_carries_the_converter_terminal_fields_its_reader_reads() {
    // A Surge converter terminal states the AC voltage setpoint, the reactive
    // limits, and the loss model, and `read_hvdc_link` reads all three. The
    // writer used to state none of them, so they were lost with no warning; the
    // sending end's terminal voltage came back as 1.0 and the received power
    // came back negated.
    let net = parse_matpower_file(data("t_case9_dcline.m")).unwrap();
    let surge = emit_value(&net, TargetFormat::SurgeJson).unwrap();
    let back = parse_str(&surge.text, "surge-json").unwrap().network;
    assert_eq!(back.hvdc().len(), net.hvdc().len());

    for (a, b) in net.hvdc().iter().zip(back.hvdc()) {
        for (field, x, y) in [
            ("vf", a.vf, b.vf),
            ("vt", a.vt, b.vt),
            ("qminf", a.qminf, b.qminf),
            ("qmaxf", a.qmaxf, b.qmaxf),
            ("qmint", a.qmint, b.qmint),
            ("qmaxt", a.qmaxt, b.qmaxt),
            ("loss0", a.loss0, b.loss0),
            ("loss1", a.loss1, b.loss1),
        ] {
            assert!((x - y).abs() < 1e-9, "{field} changed: {x} != {y}");
        }
        // A Surge link states the setpoint and the loss model, so the received
        // power is derived rather than read. It matches wherever the source's
        // own Pt agrees with its loss model, and is warned about where it does
        // not.
        let derived = a.pf - a.loss0 - a.loss1 * a.pf;
        assert!((b.pt - derived).abs() < 1e-9, "pt is the delivered power");
    }

    // dcline 2 states Pt = 1.96 with no losses, which the loss model cannot
    // reproduce, and dcline 4 states a usage cost (from `mpc.dclinecost`) that
    // a Surge link has no slot for; those are the two lines the writer reports.
    let lines = surge.render_diagnostics();
    let dropped: Vec<_> = lines
        .iter()
        .filter(|w| w.contains("received power"))
        .collect();
    assert_eq!(dropped.len(), 2, "two lines disagree, got {dropped:?}");
    assert!(dropped[0].contains("dcline 2"), "got {dropped:?}");
    assert!(dropped[1].contains("dcline 4"), "got {dropped:?}");
}

#[test]
fn pslf_carries_the_voltage_setpoint_of_a_bus_with_no_base_kv() {
    // EPC states a generator setpoint as controlled kV (`reg_kv`), which a bus
    // with no nominal kV cannot express. The bus `vsched` column is per unit
    // and needs no base, so the setpoint rides there instead of being dropped.
    let net = parse_matpower_file(data("case14.m")).unwrap();
    assert!(
        net.buses().iter().all(|b| b.base_kv == 0.0),
        "case14 states no base kV, which is what makes reg_kv unusable"
    );

    let pslf = emit_value(&net, TargetFormat::Pslf).unwrap();
    assert!(
        !pslf
            .render_diagnostics()
            .iter()
            .any(|w| w.contains("voltage setpoint")),
        "the setpoint is carried, not dropped: {:?}",
        pslf.render_diagnostics()
    );
    let back = parse_pslf(&pslf.text).unwrap();
    assert_eq!(back.generators().len(), net.generators().len());
    for (a, b) in net.generators().iter().zip(back.generators()) {
        assert!(
            (a.vg - b.vg).abs() < 1e-9,
            "generator at bus {} setpoint changed: {} != {}",
            a.bus,
            a.vg,
            b.vg
        );
    }
}

#[test]
fn powermodels_reader_handles_per_unit_input() {
    // A per_unit=true PowerModels file: powers in p.u., angles in radians, cost
    // coefficients scaled by base powers. The reader must invert all three.
    let json = r#"{
      "baseMVA": 100.0, "per_unit": true, "name": "pu",
      "bus": {"1": {"bus_i":1,"index":1,"bus_type":3,"vm":1.0,"va":0.0,"vmax":1.1,"vmin":0.9,"base_kv":230.0,"area":1,"zone":1}},
      "branch": {"1": {"index":1,"f_bus":1,"t_bus":1,"br_r":0.0,"br_x":0.1,"b_fr":0.0,"b_to":0.0,"g_fr":0.0,"g_to":0.0,"tap":1.0,"shift":0.0,"br_status":1,"angmin":-0.5236,"angmax":0.5236,"transformer":false}},
      "gen": {"1": {"index":1,"gen_bus":1,"pg":2.0,"qg":0.0,"qmax":1.0,"qmin":-1.0,"vg":1.0,"mbase":100.0,"gen_status":1,"pmax":3.0,"pmin":0.0,"model":2,"ncost":3,"startup":0.0,"shutdown":0.0,"cost":[430.293,2000.0,0.0]}},
      "load": {}, "shunt": {}, "dcline": {}, "storage": {}
    }"#;
    let net = parse_powermodels_json(json).unwrap();
    let g = &net.generators()[0];
    assert!((g.pg - 200.0).abs() < 1e-6, "pg p.u.→MW"); // 2.0 * 100
    assert!((g.pmax - 300.0).abs() < 1e-6);
    assert!((net.branches()[0].angmax - 30.0).abs() < 1e-2, "rad→deg"); // 0.5236 rad
    let cost = g.cost.as_ref().unwrap();
    assert!(
        (cost.coeffs[0] - 0.043_029_3).abs() < 1e-6,
        "c2 un-scaled by base²"
    );
    assert!((cost.coeffs[1] - 20.0).abs() < 1e-6, "c1 un-scaled by base");
}

#[test]
fn readers_reject_malformed_input() {
    // Identity/structure errors must surface, not silently default.
    assert!(parse_powermodels_json("not json").is_err());
    assert!(
        parse_powermodels_json(r#"{"per_unit":false}"#).is_err(),
        "missing baseMVA"
    );
    let no_id = r#"{"baseMVA":100,"bus":{"1":{"bus_type":1,"vm":1.0}},"branch":{},"gen":{},"load":{},"shunt":{}}"#;
    assert!(
        parse_powermodels_json(no_id).is_err(),
        "bus missing id must error"
    );
    let dangling = r#"{"baseMVA":100,"bus":{"1":{"bus_i":1,"index":1,"bus_type":3,"vm":1.0,"va":0.0,"vmax":1.1,"vmin":0.9,"base_kv":1.0,"area":1,"zone":1}},
      "branch":{"1":{"index":1,"f_bus":1,"t_bus":99,"br_r":0,"br_x":0.1,"b_fr":0,"b_to":0,"tap":1,"shift":0,"br_status":1,"angmin":-1,"angmax":1,"transformer":false}},
      "gen":{},"load":{},"shunt":{}}"#;
    assert!(
        parse_powermodels_json(dangling).is_err(),
        "dangling branch ref must error"
    );
    assert!(parse_psse("").is_err(), "empty PSS/E");
    assert!(
        parse_powerworld("// only a comment\n").is_err(),
        "no DATA blocks"
    );
}

#[test]
fn matpower_target_round_trips() {
    let parsed = parse_file(data("case14.m"), Some("matpower")).unwrap();
    let conv = parsed.emit(TargetFormat::Matpower).unwrap();
    assert_eq!(conv.render_diagnostics(), [] as [std::string::String; 0]);
    // The matpower target of an unchanged parsed module is the lossless
    // echo: byte-identical to the source.
    let src = std::fs::read_to_string(data("case14.m")).unwrap();
    assert_eq!(conv.text, src);
}

#[test]
fn powermodels_phase_shifter_is_a_line_not_a_transformer() {
    // A pure phase shifter (raw tap 0, nonzero shift in column 10) is a line under
    // PowerModels' rule, while its shift is preserved and converted to radians.
    // This is the case that distinguishes the raw-tap rule from the old
    // tap-or-shift one; no vendored fixture carries it.
    let src = "\
function mpc = ps
mpc.baseMVA = 100;
mpc.bus = [
\t1 3 0 0 0 0 1 1 0 345 1 1.1 0.9;
\t2 1 10 5 0 0 1 1 0 345 1 1.1 0.9;
];
mpc.branch = [
\t1 2 0.01 0.05 0.0 0 0 0 0 30 1 -360 360;
];
";
    let net = parse_matpower(src).unwrap();
    let v: Value = serde_json::from_str(&emit_powermodels_json(&net).text).unwrap();
    let b1 = &v["branch"]["1"];
    assert_eq!(
        b1["transformer"],
        Value::Bool(false),
        "phase shifter must be a line"
    );
    let shift = b1["shift"].as_f64().unwrap();
    assert!(
        (shift - 30.0_f64.to_radians()).abs() < 1e-9,
        "shift converted to radians"
    );
}

#[test]
fn powermodels_dcline_flips_pt_qf_qt_sign() {
    // PowerModels stores Pt/Qf/Qt with the opposite sign to MATPOWER. The writer
    // emits the flipped sign; the reader un-flips it (so the round-trip cancels and
    // can't catch a sign error on its own — this checks the absolute sign).
    let net = parse_matpower_file(data("t_case9_dcline.m")).unwrap();
    let dc = net
        .hvdc()
        .iter()
        .find(|d| d.pt != 0.0)
        .expect("a dcline with nonzero Pt");
    let v: Value = serde_json::from_str(&emit_powermodels_json(&net).text).unwrap();
    let obj = v["dcline"]
        .as_object()
        .unwrap()
        .values()
        .find(|d| {
            d["f_bus"].as_u64() == Some(dc.from.0 as u64)
                && d["t_bus"].as_u64() == Some(dc.to.0 as u64)
        })
        .expect("emitted dcline with matching endpoints");
    let emitted_pt = obj["pt"].as_f64().unwrap();
    assert!(
        emitted_pt.signum() != dc.pt.signum(),
        "pt sign must flip on write"
    );
    assert!(
        (emitted_pt + dc.pt / net.base_mva()).abs() < 1e-9,
        "pt = -Pt / base"
    );
}

#[test]
fn powermodels_dcline_cost_round_trips() {
    let mut net = parse_matpower_file(data("t_case9_dcline.m")).unwrap();
    let dc = net.hvdc_mut().first_mut().expect("fixture has dclines");
    dc.cost = Some(powerio_tx::network::GenCost::new(
        2,
        0.0,
        0.0,
        vec![0.02, 3.0, 10.0],
    ));

    let back = parse_powermodels_json(&emit_powermodels_json(&net).text).unwrap();
    let got = back.hvdc()[0].cost.as_ref().expect("dcline cost survives");
    assert_eq!(got.model, 2);
    assert_eq!(got.ncost, 3);
    for (got, want) in got.coeffs.iter().zip([0.02, 3.0, 10.0]) {
        assert!((got - want).abs() < 1e-9, "{got} != {want}");
    }
}

#[test]
fn powermodels_storage_ps_qs_stay_raw() {
    // PowerModels' make_per_unit! leaves storage ps/qs as setpoints (raw) while
    // scaling energy/ratings/limits by base. The reader must mirror that split.
    // No vendored fixture has storage, so feed an inline per_unit=true record.
    let json = r#"{
      "baseMVA": 100.0, "per_unit": true, "name": "st",
      "bus": {"1": {"bus_i":1,"index":1,"bus_type":3,"vm":1.0,"va":0.0,"vmax":1.1,"vmin":0.9,"base_kv":1.0,"area":1,"zone":1}},
      "branch": {}, "gen": {}, "load": {}, "shunt": {}, "dcline": {},
      "storage": {"1": {"index":1,"storage_bus":1,"ps":0.5,"qs":0.25,"energy":1.0,"energy_rating":6.0,"charge_rating":3.0,"discharge_rating":3.0,"charge_efficiency":0.9,"discharge_efficiency":0.9,"thermal_rating":3.0,"qmin":-1.0,"qmax":1.0,"r":0.0,"x":0.0,"p_loss":0.0,"q_loss":0.0,"status":1}}
    }"#;
    let net = parse_powermodels_json(json).unwrap();
    let s = &net.storage()[0];
    assert!((s.ps - 0.5).abs() < 1e-9, "ps stays raw");
    assert!((s.qs - 0.25).abs() < 1e-9, "qs stays raw");
    assert!(
        (s.energy_rating - 600.0).abs() < 1e-6,
        "energy_rating ×base"
    ); // 6.0 · 100
    assert!((s.qmax - 100.0).abs() < 1e-6, "qmax ×base"); // 1.0 · 100
}

#[test]
fn powermodels_unbounded_limit_round_trips_as_infinity() {
    // A gen qmax = Inf writes as JSON null (with a warning); the reader must read it
    // back as unbounded, not as a binding 0.0.
    let mut net = parse_matpower_file(data("case9.m")).unwrap();
    net.generators_mut()[0].qmax = f64::INFINITY;
    net.generators_mut()[0].qmin = f64::NEG_INFINITY;
    let conv = emit_powermodels_json(&net);
    assert!(
        conv.render_diagnostics()
            .iter()
            .any(|w| w.contains("non-finite")),
        "expected null warning"
    );
    let back = parse_powermodels_json(&conv.text).unwrap();
    assert!(back.generators()[0].qmax.is_infinite() && back.generators()[0].qmax > 0.0);
    assert!(back.generators()[0].qmin.is_infinite() && back.generators()[0].qmin < 0.0);
}

#[test]
fn parse_file_accepts_uppercase_and_mixed_case_extensions() {
    // Issue #97: .RAW / .Raw / .M / .JSON / .AUX must work identically to their
    // lowercase forms; extension detection is case-insensitive.
    let dir = std::env::temp_dir();

    let raw_src = std::fs::read_to_string(data("psse/case14.raw")).unwrap();
    for ext in ["RAW", "Raw", "rAw"] {
        let path = dir.join(format!("powerio_test_issue97.{ext}"));
        std::fs::write(&path, &raw_src).unwrap();
        let result = parse_file(&path, None);
        let _ = std::fs::remove_file(&path);
        let net = result
            .unwrap_or_else(|e| panic!(".{ext} extension should be accepted: {e}"))
            .network;
        assert_eq!(net.buses().len(), 14, ".{ext}: wrong bus count");
    }

    // One uppercase probe per remaining extension; the JSON goes through the
    // egret-vs-PowerModels sniff, the AUX through the PowerWorld reader.
    let net = parse_matpower_file(data("case14.m")).unwrap();
    let m_src = std::fs::read_to_string(data("case14.m")).unwrap();
    for (ext, src) in [
        ("M", m_src),
        ("JSON", emit_powermodels_json(&net).text),
        ("AUX", emit_powerworld(&net).text),
    ] {
        let path = dir.join(format!("powerio_test_issue97.{ext}"));
        std::fs::write(&path, &src).unwrap();
        let result = parse_file(&path, None);
        let _ = std::fs::remove_file(&path);
        let parsed = result
            .unwrap_or_else(|e| panic!(".{ext} extension should be accepted: {e}"))
            .network;
        assert_eq!(parsed.buses().len(), 14, ".{ext}: wrong bus count");
    }
}

#[test]
fn oos_fixture_marks_out_of_service_elements() {
    // t_case9_oos.m turns gen 2 and branch 5-6 out of service; the parse must carry
    // those in_service=false flags.
    // The fixture otherwise runs only in the Julia validators.
    let net = parse_matpower_file(data("t_case9_oos.m")).unwrap();
    assert_eq!(net.generators().iter().filter(|g| !g.in_service).count(), 1);
    let br = net
        .branches()
        .iter()
        .find(|b| b.from == BusId(5) && b.to == BusId(6))
        .expect("branch 5-6");
    assert!(!br.in_service, "branch 5-6 is out of service");
}

// --- genuine third-party fixtures (tests/data/pandapower, tests/data/pypsa) ---

fn close(a: f64, b: f64) {
    assert!(
        (a - b).abs() <= 1e-9 * (1.0 + a.abs().max(b.abs())),
        "{a} vs {b}"
    );
}

#[test]
fn parse_file_dispatch_precedes_the_text_read() {
    // Format selection errors must be UnknownFormat, never the UTF-8 read
    // error a binary file would hit first: the .pwd display sibling ships
    // next to every case in the wild and gets its display API pointer, and an
    // unmapped extension errors without touching the file at all.
    let dir = std::env::temp_dir();

    let pwd = dir.join("powerio_test_dispatch.pwd");
    std::fs::write(&pwd, [0x32u8, 0, 0, 0, 0xff, 0xfe, 0x80, 0x81]).unwrap();
    let err = parse_file(&pwd, None).unwrap_err();
    let _ = std::fs::remove_file(&pwd);
    assert_eq!(err.category(), powerio_core::ErrorCategory::Request);
    assert!(err.to_string().contains("powerio.GeoLayer"), "{err}");

    // Source acquisition precedes format detection: a missing file fails as
    // an Io error before the unmapped extension is consulted, and an existing
    // file with an unmapped extension is a Request refusal.
    let missing = parse_file(dir.join("powerio_test_dispatch.xyz"), None).unwrap_err();
    assert_eq!(missing.category(), powerio_core::ErrorCategory::Io);
    let unmapped = dir.join("powerio_test_dispatch_existing.xyz");
    std::fs::write(&unmapped, b"data").unwrap();
    let err = parse_file(&unmapped, None).unwrap_err();
    let _ = std::fs::remove_file(&unmapped);
    assert_eq!(err.category(), powerio_core::ErrorCategory::Request);
}

#[test]
// Pass-through values compare exactly: a deviation means a column was misread.
#[allow(clippy::float_cmp)]
fn pandapower_genuine_fixture_reads() {
    // tests/data/pandapower/example.json was written by pandapower 3.2.2
    // (provenance in the directory README): example_simple() plus a storage
    // unit and a dcline. sn_mva = 1, f_hz = 50.
    let parsed = parse_file(data("pandapower/example.json"), None).unwrap();
    let net = &parsed.network;
    assert_eq!(net.source_format(), SourceFormat::PandapowerJson);
    assert_eq!(net.base_mva(), 1.0);

    // pandas index 0..=6 shifts to BusId 1..=7.
    let ids: Vec<usize> = net.buses().iter().map(|b| b.id.0).collect();
    assert_eq!(ids, (1..=7).collect::<Vec<_>>());
    assert_eq!(net.buses()[0].name.as_deref(), Some("HV Busbar"));

    // ext_grid on pp bus 0 -> Ref; gen (slack=False) on pp bus 5 -> Pv; the
    // sgen on pp bus 6 is a PQ injection and leaves its bus kind alone.
    assert_eq!(net.buses()[0].kind, BusType::Ref);
    assert_eq!(net.buses()[5].kind, BusType::Pv);
    assert_eq!(net.buses()[6].kind, BusType::Pq);

    // gen + ext_grid + sgen, in table order.
    assert_eq!(net.generators().len(), 3);
    let g = &net.generators()[0];
    assert_eq!(g.bus, BusId(6));
    assert_eq!(g.pg, 6.0);
    assert_eq!(g.vg, 1.03);
    let ext = &net.generators()[1];
    assert_eq!(ext.bus, BusId(1));
    assert_eq!(ext.vg, 1.02);
    assert_eq!(ext.pg, 0.0);
    let sgen = &net.generators()[2];
    assert_eq!(sgen.bus, BusId(7));
    assert_eq!(sgen.pg, 2.0);
    assert_eq!(sgen.qg, -0.5);
    assert_eq!(sgen.pmax, 2.0); // max_p_mw absent -> defaults to p_mw

    // load scaling 0.6 applies to p and q.
    assert_eq!(net.loads().len(), 1);
    close(net.loads()[0].p, 2.0 * 0.6);
    close(net.loads()[0].q, 4.0 * 0.6);

    // shunt: q_mvar = -0.96 -> b = +0.96 (MATPOWER sign).
    assert_eq!(net.shunts().len(), 1);
    assert_eq!(net.shunts()[0].bus, BusId(3));
    close(net.shunts()[0].b, 0.96);

    // 4 lines + 1 trafo. The trafo reconstructs r/x from vkr/vk on the sn_mva
    // base: vk=12%, vkr=0.41%, sn=25, base=1.
    assert_eq!(net.branches().len(), 5);
    let xf = net
        .branches()
        .iter()
        .find(|b| b.is_transformer())
        .expect("trafo");
    assert_eq!((xf.from, xf.to), (BusId(3), BusId(4)));
    let r = 0.41 * 1.0 / (25.0 * 100.0);
    let z = 12.0 * 1.0 / (25.0 * 100.0);
    close(xf.r, r);
    close(xf.x, (z * z - r * r).sqrt());
    assert_eq!(xf.rate_a, (25.0));
    assert_eq!(xf.shift, 150.0);
    // tap_pos == tap_neutral (0) on the hv side -> tap exactly 1.0, kept.
    assert_eq!(xf.tap, 1.0);
    assert!(
        xf.calc_terminal_charging().g_fr > 0.0,
        "pandapower pfe_kw should become typed magnetizing conductance"
    );

    // Line 1: 10 km at 110 kV. r/x/b all scale by length; b is
    // c_nf_per_km * length * 2*pi*f * zbase (pandapower build_branch).
    let l1 = net
        .branches()
        .iter()
        .find(|b| (b.from, b.to) == (BusId(1), BusId(2)))
        .expect("Line 1");
    let zb = 110.0 * 110.0 / 1.0;
    close(l1.r, 0.06 * 10.0 / zb);
    close(l1.x, 0.144 * 10.0 / zb);
    close(
        l1.b,
        144.0e-9 * 10.0 * 2.0 * std::f64::consts::PI * 50.0 * zb,
    );

    // storage and dcline land on BalancedNetwork.storage / BalancedNetwork.hvdc.
    assert_eq!(net.storage().len(), 1);
    let st = &net.storage()[0];
    assert_eq!(st.bus, BusId(7));
    assert_eq!(st.ps, 0.5);
    assert_eq!(st.qs, 0.1);
    assert_eq!(st.energy_rating, 2.0);
    assert_eq!(st.charge_rating, 0.5); // max_p_mw absent -> |ps|
    assert_eq!(st.discharge_rating, 0.5);
    assert_eq!(net.hvdc().len(), 1);
    let dc = &net.hvdc()[0];
    assert_eq!((dc.from, dc.to), (BusId(4), BusId(5)));
    assert_eq!(dc.pf, 2.0);
    close(dc.pt, 2.0 - 0.05 - 2.0 * 1.0 / 100.0);
    assert_eq!(dc.loss0, 0.05);
    close(dc.loss1, 0.01);
    assert_eq!(dc.vf, 1.01);
    assert!(dc.pmax.is_infinite());

    // Keep the unsupported switch notice distinct from the loss model remark.
    // ZIP, line conductance, and transformer magnetizing admittance are typed.
    let mut codes: Vec<_> = parsed
        .diagnostics
        .iter()
        .map(powerio_core::Diagnostic::code)
        .collect();
    codes.sort_unstable();
    assert_eq!(
        codes,
        [
            "READ.PANDAPOWER.DCLINE_PF_ONLY",
            "READ.PANDAPOWER.TABLE_UNSUPPORTED"
        ]
    );
    assert!(
        parsed.diagnostics.iter().any(|d| d.message()
            == "`switch` table ignored (8 rows): switches are not modeled; open switches are not applied"),
        "{:?}",
        parsed.render_diagnostics()
    );
}

#[test]
#[allow(clippy::float_cmp)]
fn pypsa_genuine_export_reads() {
    // tests/data/pypsa/example/ was written by PyPSA 1.2.2 export_to_csv_folder
    // (provenance in the directory README). A genuine export has no
    // powerio_base_mva column, so base_mva = 1. A directory with network.csv
    // parses as a PyPSA CSV folder without an explicit `from`.
    let parsed = parse_file(data("pypsa/example"), None).unwrap();
    let net = &parsed.network;
    assert_eq!(net.source_format(), SourceFormat::PypsaCsv);
    assert_eq!(net.name(), "example");
    assert_eq!(net.base_mva(), 1.0);

    // Non-numeric names -> scheme B: positional ids, names kept.
    assert_eq!(net.buses().len(), 3);
    let names: Vec<_> = net.buses().iter().map(|b| b.name.as_deref()).collect();
    assert_eq!(names, [Some("north"), Some("south"), Some("east")]);
    assert_eq!(net.buses()[0].id, BusId(1));
    assert_eq!(net.buses()[2].base_kv, 20.0);

    // control Slack -> Ref, PV -> Pv, PQ leaves the bus alone.
    assert_eq!(net.buses()[0].kind, BusType::Ref);
    assert_eq!(net.buses()[1].kind, BusType::Pv);
    assert_eq!(net.buses()[2].kind, BusType::Pq);

    assert_eq!(net.generators().len(), 3);
    let slack = &net.generators()[0];
    assert_eq!(slack.bus, BusId(1));
    assert_eq!(slack.pg, 50.0);
    assert_eq!(slack.pmax, 120.0);
    let cost = slack.cost.as_ref().expect("marginal cost");
    assert_eq!(cost.coeffs, vec![0.04, 12.0, 0.0]);

    // Line l1 r/x are ohms -> per unit on zbase(110 kV, base 1); the
    // transformer t1 is per unit on its own s_nom = 60 and rebases by
    // base_mva / 60.
    assert_eq!(net.branches().len(), 2);
    let line = &net.branches()[0];
    assert_eq!((line.from, line.to), (BusId(1), BusId(2)));
    let zb = 110.0 * 110.0 / 1.0;
    close(line.r, 0.5 / zb);
    close(line.x, 2.0 / zb);
    close(line.b, 1e-5 * zb);
    assert_eq!(line.rate_a, (100.0));
    let xf = &net.branches()[1];
    assert!(xf.is_transformer());
    assert_eq!((xf.from, xf.to), (BusId(2), BusId(3)));
    close(xf.r, 0.01 * 1.0 / 60.0);
    close(xf.x, 0.1 * 1.0 / 60.0);
    assert_eq!(xf.rate_a, (60.0));
    assert_eq!(xf.tap, 1.05);

    assert_eq!(net.loads().len(), 1);
    assert_eq!(net.loads()[0].bus, BusId(3));
    assert_eq!(net.loads()[0].p, 40.0);

    // storage p_nom = 25, max_hours = 4.
    assert_eq!(net.storage().len(), 1);
    let st = &net.storage()[0];
    assert_eq!(st.charge_rating, 25.0);
    assert_eq!(st.energy_rating, 100.0);
    // PyPSA p_set 3 discharges 3 MW. Storage ps is positive when charging.
    assert_eq!(st.ps, -3.0);
    assert_eq!(st.energy, 20.0);

    // link -> Hvdc, with the one fidelity warning.
    assert_eq!(net.hvdc().len(), 1);
    let h = &net.hvdc()[0];
    assert_eq!(h.pf, 10.0);
    close(h.pt, 9.7);
    assert_eq!(h.pmax, 30.0);

    assert_eq!(net.shunts().len(), 1);
    close(net.shunts()[0].b, 1e-4 * zb * 1.0);

    assert_eq!(
        parsed
            .diagnostics
            .iter()
            .map(powerio_tx::Diagnostic::message)
            .collect::<Vec<_>>(),
        vec![
            "links.csv: 1 links read as HVDC lines; PyPSA links carry no reactive or voltage data (q limits 0, voltage setpoints 1.0)"
        ]
    );
}

#[test]
fn parse_and_emit_diagnostics_stay_in_their_own_channels() {
    let path = data("pandapower/example.json");
    let text = std::fs::read_to_string(&path).unwrap();

    // parse_file and parse_str report the same warnings for the same bytes.
    let from_file = parse_file(&path, None).unwrap();
    assert!(
        from_file
            .render_diagnostics()
            .iter()
            .any(|w| w.contains("`switch`")),
        "{:?}",
        from_file.render_diagnostics()
    );
    let from_str = parse_str(&text, "pandapower-json").unwrap();
    assert_eq!(
        from_file.render_diagnostics(),
        from_str.render_diagnostics()
    );

    // A total reader yields no warnings.
    assert_eq!(
        parse_file(data("case9.m"), None)
            .unwrap()
            .render_diagnostics(),
        [] as [std::string::String; 0]
    );

    // Parse findings stay on the module. Emission reports only fidelity
    // findings produced by that operation, so callers never receive the same
    // diagnostic through two owners.
    let module = parse_module(&path, None).unwrap();
    let conv = emit_module(&module, TargetFormat::Matpower).unwrap();
    assert!(
        !conv
            .render_diagnostics()
            .iter()
            .any(|w| w.contains("`switch`")),
        "{:?}",
        conv.render_diagnostics()
    );
    assert_ne!(conv.render_diagnostics(), [] as [std::string::String; 0]);

    // A same format echo reproduces the source bytes and has no emission
    // findings; the module still owns its parse findings.
    let echo = emit_module(&module, TargetFormat::PandapowerJson).unwrap();
    assert_eq!(echo.text, text);
    assert!(
        echo.render_diagnostics().is_empty(),
        "{:?}",
        echo.render_diagnostics()
    );
    assert!(
        module
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.message().contains("`switch`"))
    );
}

#[test]
fn pypsa_empty_folder_rejected_via_parse_file() {
    let dir = tmp_dir("pypsa-empty-folder");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("buses.csv"), "name,v_nom\n").unwrap();
    let err = parse_file(&dir, Some("pypsa-csv")).unwrap_err();
    assert_eq!(err.category(), powerio_core::ErrorCategory::Parse);
    assert!(err.to_string().contains("case has no buses"), "{err}");
}

// Knock the 4-7 transformer and the bus 9 shunt out of service so case14
// carries transformers, a shunt, and out-of-service elements in one case,
// exercising the OOS transformer and OOS shunt write paths.
fn knock_out_case14(net: &mut BalancedNetwork) {
    let xf = net
        .branches_mut()
        .iter_mut()
        .find(|b| b.from == BusId(4) && b.to == BusId(7))
        .expect("case14 branch 4-7");
    assert!(xf.is_transformer(), "branch 4-7 is a transformer");
    xf.in_service = false;
    let sh = net
        .shunts_mut()
        .iter_mut()
        .find(|s| s.bus == BusId(9))
        .expect("case14 bus 9 shunt");
    sh.in_service = false;
}

#[test]
fn pandapower_json_round_trips_transformers_shunts_and_oos() {
    // case14 carries transformers (explicit taps) and a shunt, with one
    // transformer and the shunt knocked out of service; t_case9_oos an
    // out-of-service generator and line. All must survive the canonical
    // pandapower write -> read.
    for case in ["case14.m", "t_case9_oos.m"] {
        let mut net = parse_matpower_file(data(case)).unwrap();
        if case == "case14.m" {
            knock_out_case14(&mut net);
        }
        let conv = emit_value(&net, TargetFormat::PandapowerJson).unwrap();
        let back = parse_str(&conv.text, "pandapower-json").unwrap().network;
        assert_eq!(core(&back), core(&net), "{case}");
        assert_eq!(
            back.branches()
                .iter()
                .filter(|b| b.is_transformer())
                .count(),
            net.branches().iter().filter(|b| b.is_transformer()).count(),
            "{case}: transformer count"
        );
        // The writers split lines and transformers into separate tables, so
        // branch order changes; compare keyed by endpoints (no parallel
        // branches in these cases).
        for rb in net.branches() {
            let b = back
                .branches()
                .iter()
                .find(|b| b.from == rb.from && b.to == rb.to)
                .unwrap_or_else(|| panic!("{case}: branch {:?}-{:?} lost", rb.from, rb.to));
            close(b.calc_effective_tap(), rb.calc_effective_tap());
            assert_eq!(b.in_service, rb.in_service, "{case}: branch in_service");
        }
        for (g, rg) in back.generators().iter().zip(net.generators()) {
            assert_eq!(g.in_service, rg.in_service, "{case}: gen in_service");
        }
        for (s, rs) in back.shunts().iter().zip(net.shunts()) {
            assert_eq!(s.bus, rs.bus, "{case}: shunt bus");
            assert_eq!(s.in_service, rs.in_service, "{case}: shunt in_service");
        }
    }
}

#[test]
fn pypsa_csv_round_trips_transformers_shunts_and_oos() {
    for case in ["case14.m", "t_case9_oos.m"] {
        let mut net = parse_matpower_file(data(case)).unwrap();
        if case == "case14.m" {
            knock_out_case14(&mut net);
        }
        let out = tmp_dir(&format!("pypsa-rt-{case}"));
        let written = emit_pypsa_csv_folder(&net, &out).unwrap();
        assert!(
            !written
                .render_diagnostics()
                .iter()
                .any(|w| w.contains("storage")),
            "{case}: {:?}",
            written.render_diagnostics()
        );
        let back = read_pypsa_csv_folder(&out).unwrap().network;
        assert_eq!(core(&back), core(&net), "{case}");
        assert_eq!(
            back.branches()
                .iter()
                .filter(|b| b.is_transformer())
                .count(),
            net.branches().iter().filter(|b| b.is_transformer()).count(),
            "{case}: transformer count"
        );
        // The writers split lines and transformers into separate tables, so
        // branch order changes; compare keyed by endpoints (no parallel
        // branches in these cases).
        for rb in net.branches() {
            let b = back
                .branches()
                .iter()
                .find(|b| b.from == rb.from && b.to == rb.to)
                .unwrap_or_else(|| panic!("{case}: branch {:?}-{:?} lost", rb.from, rb.to));
            close(b.calc_effective_tap(), rb.calc_effective_tap());
            assert_eq!(b.in_service, rb.in_service, "{case}: branch in_service");
        }
        for (g, rg) in back.generators().iter().zip(net.generators()) {
            assert_eq!(g.in_service, rg.in_service, "{case}: gen in_service");
        }
        for (s, rs) in back.shunts().iter().zip(net.shunts()) {
            assert_eq!(s.bus, rs.bus, "{case}: shunt bus");
            assert_eq!(s.in_service, rs.in_service, "{case}: shunt in_service");
        }
    }
}

#[test]
fn gen_costs_round_trip_through_pandapower_json() {
    // case9 costs are quadratic [c2, c1, c0] = [0.11, 5.0, 150.0]; poly_cost
    // must carry all three back without reordering (a cp0/cp2 swap fails here).
    let net = parse_matpower_file(data("case9.m")).unwrap();
    let conv = emit_value(&net, TargetFormat::PandapowerJson).unwrap();
    let back = parse_str(&conv.text, "pandapower-json").unwrap().network;
    assert_eq!(back.generators().len(), net.generators().len());
    for (g, rg) in back.generators().iter().zip(net.generators()) {
        let got = &g.cost.as_ref().expect("cost survives").coeffs;
        let want = &rg.cost.as_ref().unwrap().coeffs;
        assert_eq!(got.len(), 3);
        for (a, b) in got.iter().zip(want) {
            close(*a, *b);
        }
    }
}

#[test]
fn gen_costs_round_trip_through_pypsa_csv() {
    // PyPSA carries marginal_cost (c1) and marginal_cost_quadratic (c2) only;
    // the constant term comes back as 0.
    let net = parse_matpower_file(data("case9.m")).unwrap();
    let out = tmp_dir("pypsa-costs");
    emit_pypsa_csv_folder(&net, &out).unwrap();
    let back = read_pypsa_csv_folder(&out).unwrap().network;
    for (g, rg) in back.generators().iter().zip(net.generators()) {
        let got = &g.cost.as_ref().expect("cost survives").coeffs;
        let want = &rg.cost.as_ref().unwrap().coeffs;
        assert_eq!(got.len(), 3);
        close(got[0], want[0]); // c2
        close(got[1], want[1]); // c1
        close(got[2], 0.0); // c0 is not representable
    }
}

#[test]
fn parse_str_rejects_malformed_pandapower_frames() {
    // Regression: a frame whose index is missing (or shorter than data) used to
    // panic in Row::index_usize; malformed columns/rows used to coerce to an
    // empty table and default every field.
    let frame_no_index = r#"{"_module":"pandas.core.frame","_class":"DataFrame",
        "_object":"{\"columns\":[\"vn_kv\"],\"data\":[[110.0]]}",
        "orient":"split","is_multiindex":false,"is_multicolumn":false}"#;
    let text = format!(
        r#"{{"_module":"pandapower.auxiliary","_class":"pandapowerNet",
            "_object":{{"sn_mva":100.0,"bus":{frame_no_index}}}}}"#
    );
    let err = parse_str(&text, "pandapower-json").unwrap_err().to_string();
    assert!(
        err.contains("`bus` table: index length 0 does not match data length 1"),
        "{err}"
    );

    let frame_bad_columns = r#"{"_module":"pandas.core.frame","_class":"DataFrame",
        "_object":"{\"columns\":[1,2],\"index\":[0],\"data\":[[110.0,true]]}",
        "orient":"split","is_multiindex":false,"is_multicolumn":false}"#;
    let text = format!(
        r#"{{"_module":"pandapower.auxiliary","_class":"pandapowerNet",
            "_object":{{"sn_mva":100.0,"bus":{frame_bad_columns}}}}}"#
    );
    let err = parse_str(&text, "pandapower-json").unwrap_err().to_string();
    assert!(
        err.contains("`bus` table: column names must be strings"),
        "{err}"
    );

    // Huge indices must be a parse error, not a saturating cast or an
    // overflowing `pp_idx + 1`.
    for huge in ["1e30", "18446744073709551615"] {
        let frame_huge_index = format!(
            r#"{{"_module":"pandas.core.frame","_class":"DataFrame",
            "_object":"{{\"columns\":[\"vn_kv\"],\"index\":[{huge}],\"data\":[[110.0]]}}",
            "orient":"split","is_multiindex":false,"is_multicolumn":false}}"#
        );
        let text = format!(
            r#"{{"_module":"pandapower.auxiliary","_class":"pandapowerNet",
                "_object":{{"sn_mva":100.0,"bus":{frame_huge_index}}}}}"#
        );
        let err = parse_str(&text, "pandapower-json").unwrap_err().to_string();
        assert!(
            err.contains("is not a non-negative integer in the id range"),
            "index {huge}: {err}"
        );
    }
}

#[test]
fn pypsa_written_folder_joins_on_bus_names() {
    // The PyPSA import rule: every element bus column must match a
    // buses.csv name key exactly, or PyPSA rejects the folder. Write the
    // genuine fixture with named buses back out and check the join.
    let net = parse_file(data("pypsa/example"), None).unwrap().network;
    let out = tmp_dir("pypsa-named-write");
    emit_pypsa_csv_folder(&net, &out).unwrap();

    let column = |file: &str, name: &str| -> Vec<String> {
        let text =
            std::fs::read_to_string(out.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        let mut lines = text.lines();
        let headers: Vec<&str> = lines.next().unwrap().split(',').collect();
        let col = headers
            .iter()
            .position(|h| *h == name)
            .unwrap_or_else(|| panic!("{file}: no column {name}"));
        lines
            .map(|l| l.split(',').nth(col).unwrap().to_string())
            .collect()
    };

    let keys: std::collections::BTreeSet<String> =
        column("buses.csv", "name").into_iter().collect();
    assert_eq!(
        keys.iter().map(String::as_str).collect::<Vec<_>>(),
        ["east", "north", "south"]
    );
    for (file, cols) in [
        ("generators.csv", vec!["bus"]),
        ("loads.csv", vec!["bus"]),
        ("lines.csv", vec!["bus0", "bus1"]),
        ("transformers.csv", vec!["bus0", "bus1"]),
        ("shunt_impedances.csv", vec!["bus"]),
        ("storage_units.csv", vec!["bus"]),
    ] {
        for col in cols {
            for v in column(file, col) {
                assert!(keys.contains(&v), "{file} {col}: `{v}` not in buses.csv");
            }
        }
    }

    // And the folder reads back with the references resolved by name.
    let back = read_pypsa_csv_folder(&out).unwrap().network;
    assert_eq!(back.loads()[0].bus, back.buses()[2].id);
}

#[test]
fn slackless_network_conversion_warns_for_power_flow_targets() {
    use powerio_tx::network::{BalancedNetwork, Branch, Bus, BusType};
    fn bus(id: usize, kind: BusType) -> Bus {
        Bus::new(BusId(id), kind, 1.0)
    }
    fn branch(from: usize, to: usize) -> Branch {
        Branch::new(BusId(from), BusId(to), 0.0, 0.1)
    }
    // PowerWorld .pwb stores no slack designation; converting its network to
    // a format whose solvers need one must say so instead of silently
    // emitting a case every power flow tool rejects.
    let net = BalancedNetwork::in_memory(
        "noslack",
        100.0,
        vec![bus(1, BusType::Pv), bus(2, BusType::Pq)],
        vec![branch(1, 2)],
    );
    for fmt in [
        TargetFormat::Matpower,
        TargetFormat::Psse { rev: 33 },
        TargetFormat::PowerModelsJson,
    ] {
        let conv = emit_value(&net, fmt).unwrap();
        assert!(
            conv.render_diagnostics()
                .iter()
                .any(|w| w.contains("reference (slack) bus")),
            "{fmt:?} missing the slackless warning: {:?}",
            conv.render_diagnostics()
        );
    }
    // A network with a slack stays warning free on this dimension.
    let with_ref = BalancedNetwork::in_memory(
        "slack",
        100.0,
        vec![bus(1, BusType::Ref), bus(2, BusType::Pq)],
        vec![branch(1, 2)],
    );
    assert!(
        !emit_value(&with_ref, TargetFormat::Matpower)
            .unwrap()
            .render_diagnostics()
            .iter()
            .any(|w| w.contains("reference (slack) bus"))
    );
}

#[test]
#[allow(clippy::float_cmp)]
fn network_serde_carries_non_finite_values_as_string_spellings() {
    // JSON has no Inf/NaN literal: powerio spells them "Infinity",
    // "-Infinity", "NaN" and reads either a number or a spelling back, so a
    // network with legitimate Inf limits round trips instead of degrading to
    // null. Pinned on a real case so a change to either side surfaces.
    let mut net = parse_matpower_file(data("case9.m")).unwrap();
    net.branches_mut()[2].angmax = f64::INFINITY;
    net.buses_mut()[0].vm = f64::NAN;
    let text = serde_json::to_string(&net).unwrap();
    assert!(text.contains(r#""angmax":"Infinity""#), "{text}");
    assert!(text.contains(r#""vm":"NaN""#), "{text}");

    let back: BalancedNetwork = serde_json::from_str(&text).expect("string spellings read back");
    assert_eq!(back.branches()[2].angmax, f64::INFINITY);
    assert!(back.buses()[0].vm.is_nan());

    let invalid = text.replace(r#""angmax":"Infinity""#, r#""angmax":null"#);
    let err = serde_json::from_str::<BalancedNetwork>(&invalid).expect_err("null must be refused");
    assert!(err.to_string().contains("cannot be null"), "got: {err}");
}

#[test]
fn psse_to_matpower_omits_missing_costs_without_synthesizing_zero() {
    let raw = std::fs::read_to_string(data("psse/case14.raw")).unwrap();
    let net = parse_psse(&raw).unwrap();
    assert!(net.generators().iter().all(|g| g.cost.is_none()));

    let conv = emit_value(&net, TargetFormat::Matpower).unwrap();
    assert!(conv.text.contains("mpc.gen = ["));
    assert!(!conv.text.contains("mpc.gencost = ["));
    // No costs in the source means nothing was dropped: the omitted block is
    // the source's own shape, not a loss, so it earns no warning.
    assert!(
        !conv.render_diagnostics().iter().any(|w| w.contains("cost")),
        "{:?}",
        conv.render_diagnostics()
    );
}

#[test]
fn psse_to_matpower_can_explicitly_fill_zero_costs() {
    let raw = std::fs::read_to_string(data("psse/case14.raw")).unwrap();
    let net = parse_psse(&raw).unwrap();
    let opts = EmitOptions {
        missing_gen_cost: MissingGenCostPolicy::zero(),
        gen_cost_patches: Vec::new(),
    };

    let conv = emit_module_with_options(
        &powerio_core::PioModule::new(net.clone()),
        TargetFormat::Matpower,
        &opts,
    )
    .unwrap();
    assert!(conv.text.contains("mpc.gencost = ["));
    assert!(
        conv.render_diagnostics()
            .iter()
            .any(|w| w.contains("generator cost synthesized")),
        "{:?}",
        conv.render_diagnostics()
    );
    let back = parse_matpower(&conv.text).unwrap();
    assert_eq!(back.generators().len(), net.generators().len());
    for g in back.generators() {
        let cost = g.cost.as_ref().expect("filled cost");
        assert_eq!(cost.model, 2);
        assert_eq!(cost.ncost, 3);
        assert_eq!(cost.coeffs, vec![0.0, 0.0, 0.0]);
    }
}

#[test]
fn partial_matpower_costs_preserve_existing_rows_when_fill_policy_is_explicit() {
    let mut net = parse_matpower_file(data("case9.m")).unwrap();
    let original = net.generators()[0].cost.clone().expect("case9 cost");
    net.generators_mut()[1].cost = None;

    let default = emit_value(&net, TargetFormat::Matpower).unwrap();
    assert!(!default.text.contains("mpc.gencost = ["));
    assert!(
        default
            .render_diagnostics()
            .iter()
            .any(|w| w.contains("all-or-nothing")),
        "{:?}",
        default.render_diagnostics()
    );

    let opts = EmitOptions {
        missing_gen_cost: MissingGenCostPolicy::calc_quadratic(0.01, 2.0, 3.0),
        gen_cost_patches: Vec::new(),
    };
    let filled = emit_module_with_options(
        &powerio_core::PioModule::new(net.clone()),
        TargetFormat::Matpower,
        &opts,
    )
    .unwrap();
    let back = parse_matpower(&filled.text).unwrap();
    assert_eq!(
        back.generators()[0].cost.as_ref().unwrap().coeffs,
        original.coeffs
    );
    assert_eq!(
        back.generators()[1].cost.as_ref().unwrap().coeffs,
        vec![0.01, 2.0, 3.0]
    );
}

#[test]
fn generator_cost_csv_patches_validate_index_and_bus() {
    let mut net = parse_matpower_file(data("case9.m")).unwrap();
    let bus = net.generators()[0].bus;
    let csv = format!("gen_index,bus,c2,c1,c0\n0,{bus},0.5,4.0,1.0\n");
    let patches = parse_gen_cost_csv(&csv).unwrap();
    let report = net
        .apply_gen_cost_policy(&patches, MissingGenCostPolicy::Preserve)
        .unwrap();
    assert_eq!(report.patched, 1);
    assert_eq!(
        net.generators()[0].cost.as_ref().unwrap().coeffs,
        vec![0.5, 4.0, 1.0]
    );

    let duplicate = format!("gen_index,bus,c2,c1,c0\n0,{bus},0,0,0\n0,{bus},1,1,1\n");
    let patches = parse_gen_cost_csv(&duplicate).unwrap();
    let err = net
        .apply_gen_cost_policy(&patches, MissingGenCostPolicy::Preserve)
        .unwrap_err();
    assert!(err.to_string().contains("duplicate gen_index"));

    let mismatch = "gen_index,bus,c2,c1,c0\n0,9999,0,0,0\n";
    let patches = parse_gen_cost_csv(mismatch).unwrap();
    let err = net
        .apply_gen_cost_policy(&patches, MissingGenCostPolicy::Preserve)
        .unwrap_err();
    assert!(err.to_string().contains("bus mismatch"));

    let err = parse_gen_cost_csv("gen_index,bus,c2,c1,c0\n0,1,NaN,0,0\n").unwrap_err();
    assert!(err.to_string().contains("not finite"));
}

#[test]
fn a_bare_network_object_is_not_a_case_format() {
    let text = r#"{"name":"network","base_mva":100.0,"buses":[],"branches":[]}"#;
    let source = powerio_core::Source::from_memory("network.json", text.as_bytes()).unwrap();
    let error = powerio_tx::parse(source).expect_err("an unmarked object must not parse");
    assert!(error.to_string().contains("cannot infer JSON format"));
}

#[test]
fn the_retired_powerio_json_token_gets_guidance() {
    let err = parse_str("x", "powerio-json").unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("unknown or unsupported case format"), "{msg}");
}

#[test]
fn nameless_json_text_sniffs_like_a_json_file() {
    // An in-memory source has no extension to state, so a JSON case document
    // is detected from its content. Non-JSON text keeps the extension refusal.
    let net = parse_matpower_file(data("case14.m")).unwrap();

    let pm = emit_module(
        &powerio_core::PioModule::new(net),
        TargetFormat::PowerModelsJson,
    )
    .unwrap()
    .text;
    let source = powerio_core::Source::from_memory("<memory>", pm.into_bytes()).unwrap();
    let parsed = powerio_tx::parse(source).expect("nameless PowerModels JSON parses");
    assert_eq!(parsed.value().buses().len(), 14);
    assert_eq!(
        parsed.value().source_format(),
        SourceFormat::PowerModelsJson
    );

    let source = powerio_core::Source::from_memory("<memory>", b"not a case".to_vec()).unwrap();
    let error = powerio_tx::parse(source).unwrap_err();
    assert!(
        error.to_string().contains("cannot infer"),
        "non-JSON text keeps the extension refusal: {error}"
    );
}

#[test]
fn the_internal_goc3_decoder_builds_the_instance_network() {
    let (net, _diagnostics, _document) =
        powerio_tx::__internal::parse_goc3_instance_network(GOC3_TINY).unwrap();

    assert_eq!(net.source_format(), SourceFormat::Goc3Json);
    assert_close(net.base_mva(), 100.0);
    assert_eq!(net.buses().len(), 2);
    assert_eq!(net.buses()[0].id, BusId(1));
    assert_eq!(net.buses()[0].kind, BusType::Ref);
    assert!((net.buses()[0].va - 0.1 * 180.0 / std::f64::consts::PI).abs() < 1e-12);
    assert_eq!(net.buses()[1].kind, BusType::Pq);

    assert_eq!(net.branches().len(), 2);
    assert_eq!(net.branches()[0].from, BusId(1));
    assert_eq!(net.branches()[0].to, BusId(2));
    assert_close(net.branches()[0].rate_a, 200.0);
    assert_close(net.branches()[0].rate_b, 200.0);
    assert_close(net.branches()[0].rate_c, 250.0);
    // additional_shunt=1: b/2 per terminal is added to the extra shunts
    // (b_fr = 0.04/2 + 0.002, b_to = 0.04/2 + 0.004).
    assert_eq!(
        net.branches()[0].charging,
        Some(BranchCharging::new(0.001, 0.022, 0.003, 0.024))
    );
    // ac_line carries no bus angle difference limit.
    assert_close(net.branches()[0].angmin, -360.0);
    assert_close(net.branches()[0].angmax, 360.0);
    assert_close(net.branches()[1].tap, 1.03);
    assert!((net.branches()[1].shift - 0.05 * 180.0 / std::f64::consts::PI).abs() < 1e-12);
    // ta_lb/ta_ub are SCUC phase shift decision bounds, not automatic branch
    // control settings or bus angle difference limits.
    assert_close(net.branches()[1].angmin, -360.0);
    assert_close(net.branches()[1].angmax, 360.0);
    assert!(net.branches()[1].control.is_none());

    assert_eq!(net.shunts().len(), 1);
    assert_eq!(net.shunts()[0].bus, BusId(2));
    assert_close(net.shunts()[0].g, 2.0);
    assert_close(net.shunts()[0].b, -4.0);

    assert_eq!(net.generators().len(), 1);
    let generator = &net.generators()[0];
    assert_eq!(generator.bus, BusId(1));
    // initial_status.on_status = 0 marks the unit offline.
    assert!(!generator.in_service);
    assert_close(generator.pmin, 10.0);
    assert_close(generator.pmax, 100.0);
    assert_close(generator.qmin, -20.0);
    assert_close(generator.qmax, 40.0);
    let cost = generator.cost.as_ref().unwrap();
    assert_eq!(cost.model, 1);
    assert_close(cost.startup, 5.0);
    assert_close(cost.shutdown, 6.0);
    assert_eq!(cost.ncost, 3);
    assert_eq!(cost.coeffs, vec![0.0, 0.0, 10.0, 100.0, 100.0, 1180.0]);

    assert_eq!(net.loads().len(), 1);
    assert_eq!(net.loads()[0].bus, BusId(2));
    assert!(!net.loads()[0].in_service);
    assert_close(net.loads()[0].p, 40.0);
    assert_close(net.loads()[0].q, 15.0);

    assert_eq!(net.hvdc().len(), 1);
    assert_close(net.hvdc()[0].pmax, 50.0);
    assert_close(net.hvdc()[0].pmin, -50.0);
    assert_close(net.hvdc()[0].pf, 10.0);
    assert_close(net.hvdc()[0].qmaxf, 20.0);
    assert_close(net.hvdc()[0].qmaxt, 25.0);

    let matpower = emit_value(&net, TargetFormat::Matpower).unwrap();
    assert!(matpower.text.contains("mpc.bus"));
}

#[test]
fn goc3_requires_the_declared_system_base() {
    let without_base = GOC3_TINY.replacen(r#""base_norm_mva": 100.0"#, "", 1);
    let error = powerio_tx::__internal::parse_goc3_instance_network(&without_base).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("missing required number `network.general.base_norm_mva`"),
        "{error}"
    );
}

#[test]
fn goc3_write_without_retained_source_is_write_unsupported() {
    // A bare network cannot produce a GO Challenge 3 calculation file.
    let net = rich_audit_network();
    let err = emit_value(&net, TargetFormat::Goc3Json).unwrap_err();
    assert_eq!(err.category(), powerio_core::ErrorCategory::Request);
    assert!(
        err.to_string()
            .ends_with("goc3-json is a read only format with no writer"),
        "{err}"
    );
}

#[test]
fn goc3_rejects_unknown_bus_ref_even_when_digits_match() {
    let bad = GOC3_TINY.replacen(r#""to_bus": "bus_01""#, r#""to_bus": "missing_bus_01""#, 1);
    let err = powerio_tx::__internal::parse_goc3_instance_network(&bad).unwrap_err();
    assert!(
        err.to_string().contains("unknown bus uid `missing_bus_01`"),
        "{err}"
    );
}

#[test]
fn goc3_accepts_nonnumeric_bus_uids_by_exact_reference() {
    let src = r#"{
      "network": {
        "general": {"base_norm_mva": 100.0},
        "bus": [
          {"uid": "slack", "base_nom_volt": 230.0},
          {"uid": "load", "base_nom_volt": 115.0}
        ],
        "ac_line": [
          {"uid": "line", "fr_bus": "slack", "to_bus": "load", "r": 0.01, "x": 0.1, "initial_status": {"on_status": 1}}
        ],
        "simple_dispatchable_device": [
          {"uid": "gen_a", "bus": "slack", "device_type": "producer", "initial_status": {"p": 0.1, "q": 0.0}},
          {"uid": "load_a", "bus": "load", "device_type": "consumer", "initial_status": {"p": 0.2, "q": 0.1}}
        ]
      },
      "time_series_input": {
        "general": {"time_periods": 1, "interval_duration": [1.0]},
        "simple_dispatchable_device": [
          {"uid": "gen_a", "p_lb": [0.0], "p_ub": [1.0], "q_lb": [-0.5], "q_ub": [0.5]},
          {"uid": "load_a", "p_ub": [0.2], "q_ub": [0.1]}
        ]
      }
    }"#;
    let (net, _diagnostics, _document) =
        powerio_tx::__internal::parse_goc3_instance_network(src).unwrap();
    assert_eq!(net.buses()[0].id, BusId(1));
    assert_eq!(net.buses()[1].id, BusId(2));
    assert_eq!(net.branches()[0].from, BusId(1));
    assert_eq!(net.branches()[0].to, BusId(2));
}

#[test]
fn powerio_tx_refuses_a_goc3_calculation_source() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("powerio-goc3-{stamp}.json"));
    std::fs::write(&path, GOC3_TINY).unwrap();

    let error = parse_file(&path, None).unwrap_err();
    assert_eq!(error.category(), powerio_core::ErrorCategory::Request);
    assert!(
        error
            .to_string()
            .contains("use powerio::parse to obtain AcScucInstance or AcScucSolution"),
        "{error}"
    );

    let _ = std::fs::remove_file(path);
}

#[test]
fn parses_surge_json_network() {
    let parsed = parse_str(SURGE_TINY, "surge-json").unwrap();
    let net = parsed.network.clone();

    assert_eq!(net.source_format(), SourceFormat::SurgeJson);
    assert_eq!(net.name(), "surge-tiny");
    assert_close(net.base_mva(), 100.0);
    assert_close(net.base_frequency(), 50.0);
    assert_eq!(net.buses().len(), 2);
    assert_eq!(net.buses()[0].kind, BusType::Ref);
    assert!((net.buses()[0].va - 0.1 * 180.0 / std::f64::consts::PI).abs() < 1e-12);

    assert_eq!(net.loads().len(), 1);
    match net.loads()[0].voltage_model.as_ref().unwrap() {
        LoadVoltageModel::Zip {
            p_constant_power,
            q_constant_power,
            p_constant_current,
            q_constant_current,
            p_constant_impedance,
            q_constant_impedance,
            ..
        } => {
            assert_close(*p_constant_power, 5.0);
            assert_close(*q_constant_power, 2.0);
            assert_close(*p_constant_current, 2.0);
            assert_close(*q_constant_current, 1.0);
            assert_close(*p_constant_impedance, 3.0);
            assert_close(*q_constant_impedance, 2.0);
        }
        other => panic!("unexpected load model: {other:?}"),
    }

    // Surge keeps a bus's whole shunt admittance on the bus; the fixed shunt
    // record names equipment already inside that total (#919). The bus keeps
    // the remainder and the record becomes a shunt of its own.
    assert_eq!(net.shunts().len(), 2);
    assert_close(net.shunts().iter().map(|s| s.g).sum(), 1.0);
    assert_close(net.shunts().iter().map(|s| s.b).sum(), -2.0);
    assert_eq!(net.shunts()[1].uid.as_deref(), Some("shunt_1"));
    assert_close(net.shunts()[0].g, 0.5);
    assert_close(net.shunts()[0].b, -0.5);

    assert_eq!(net.branches().len(), 1);
    let branch = &net.branches()[0];
    assert_close(branch.tap, 0.0);
    // The end shunts add to the pi model's b/2 at each end (#919).
    let charging = branch.charging.unwrap();
    assert_close(charging.g_fr, 0.001);
    assert_close(charging.b_fr, 0.035 + 0.002);
    assert_close(charging.g_to, 0.003);
    assert_close(charging.b_to, 0.035 + 0.004);
    assert_eq!(
        branch.current_ratings,
        Some(BranchCurrentRatings::new(500.0, 600.0, 700.0))
    );
    assert_eq!(
        branch.solution,
        Some(BranchSolution::new(1.0, 0.5, -0.9, -0.4))
    );

    assert_eq!(net.generators().len(), 1);
    let generator = &net.generators()[0];
    assert_eq!(generator.regulated_bus, Some(BusId(2)));
    assert_close(generator.pg, 50.0);
    assert_eq!(
        generator.cost.as_ref().unwrap().coeffs,
        vec![0.01, 2.0, 0.0]
    );

    assert_eq!(net.storage().len(), 1);
    assert_eq!(net.storage()[0].bus, BusId(2));
    assert_close(net.storage()[0].charge_rating, 12.0);
    assert_close(net.storage()[0].discharge_rating, 10.0);
    assert_eq!(net.storage()[0].current_rating, Some(300.0));

    assert_eq!(net.hvdc().len(), 1);
    assert_close(net.hvdc()[0].pf, 25.0);
    assert_close(net.hvdc()[0].qmaxf, 6.0);
    assert_close(net.hvdc()[0].qmaxt, 5.0);

    let echo = parsed.emit(TargetFormat::SurgeJson).unwrap();
    assert_eq!(echo.text, SURGE_TINY);
    let matpower = emit_value(&net, TargetFormat::Matpower).unwrap();
    assert!(matpower.text.contains("mpc.branch"));
    assert!(has_warning(
        &matpower.render_diagnostics(),
        "system base frequency"
    ));
}

#[test]
fn surge_storage_generator_is_not_duplicated_after_canonical_write() {
    let net = parse_str(SURGE_TINY, "surge-json").unwrap().network;
    assert_eq!(net.generators().len(), 1);
    assert_eq!(net.storage().len(), 1);

    let surge = emit_value(&net, TargetFormat::SurgeJson).unwrap();
    let back = parse_str(&surge.text, "surge-json").unwrap().network;

    assert_eq!(back.generators().len(), 1);
    assert_eq!(back.storage().len(), 1);
    assert_eq!(back.storage()[0].bus, BusId(2));
    assert!(surge.text.contains(r#""storage""#));
}

#[test]
fn surge_storage_current_uses_the_edited_value_even_when_cleared() {
    let mut net = parse_str(SURGE_TINY, "surge-json").unwrap().network;
    assert_eq!(net.storage()[0].current_rating, Some(300.0));
    for rating in [None, Some(24.0), Some(0.0), Some(300.0)] {
        net.storage_mut()[0].current_rating = rating;
        let out = emit_value(&net, TargetFormat::SurgeJson).unwrap();
        let restored = parse_str(&out.text, "surge-json").unwrap().network;
        assert_eq!(restored.storage()[0].current_rating, rating);
        let warned = out.diagnostics.iter().any(|d| {
            d.message().contains("storage current rating")
                && d.message().contains("No current unit")
        });
        assert_eq!(warned, rating.is_some());
    }
}

#[test]
fn surge_storage_generator_states_output_positive_power() {
    // Surge states a storage unit as a generator: p and q are output and
    // pmin = -charge limit. PowerIO's Storage.ps and qs are withdrawal.
    let mut net = parse_str(SURGE_TINY, "surge-json").unwrap().network;
    let storage = &net.storage()[0];
    assert_close(storage.ps, 3.0);
    assert_close(storage.qs, -1.0);
    assert_close(storage.qmin, -5.0);
    assert_close(storage.qmax, 5.0);

    net.storage_mut()[0].qmin = -2.0;
    let surge = emit_value(&net, TargetFormat::SurgeJson).unwrap();
    let doc: Value = serde_json::from_str(&surge.text).unwrap();
    let generator = doc["network"]["generators"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g.get("storage").is_some())
        .unwrap();
    assert_eq!(generator["p"], -3.0);
    assert_eq!(generator["q"], 1.0);
    assert_eq!(generator["qmin"], -5.0);
    assert_eq!(generator["qmax"], 2.0);
    assert_eq!(generator["pmin"], -12.0);
    assert_eq!(generator["pmax"], 10.0);

    // A zero stays +0.0 through the writer and the reader.
    net.storage_mut()[0].qs = 0.0;
    let surge = emit_value(&net, TargetFormat::SurgeJson).unwrap();
    let doc: Value = serde_json::from_str(&surge.text).unwrap();
    let q = doc["network"]["generators"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g.get("storage").is_some())
        .unwrap()["q"]
        .as_f64()
        .unwrap();
    assert!(q == 0.0 && q.is_sign_positive());
    let back = parse_str(&surge.text, "surge-json").unwrap().network;
    assert!(back.storage()[0].qs.is_sign_positive());
}

#[test]
fn surge_writer_round_trips_supported_core_fields() {
    let net = rich_audit_network();
    let conv = emit_value(&net, TargetFormat::SurgeJson).unwrap();
    assert!(has_warning(
        &conv.render_diagnostics(),
        "No current unit was specified"
    ));
    let back = parse_str(&conv.text, "surge-json").unwrap().network;

    assert_eq!(back.source_format(), SourceFormat::SurgeJson);
    assert_eq!(back.loads().len(), 1);
    assert!(matches!(
        back.loads()[0].voltage_model,
        Some(LoadVoltageModel::Zip { .. })
    ));
    assert_eq!(
        back.branches()[0].charging,
        Some(BranchCharging::new(0.01, 0.02, 0.0, 0.05))
    );
    assert_eq!(
        back.branches()[0].current_ratings,
        Some(BranchCurrentRatings::new(500.0, 600.0, 700.0))
    );
    assert_eq!(
        back.branches()[0].solution,
        Some(BranchSolution::new(1.0, 0.5, -0.9, -0.4))
    );
}

/// Two parallel 10-20 lines and a reversed 20-10 line, from the #915
/// reproducer: MATPOWER carries no circuit id.
const CASE_PARALLEL_SURGE: &str = "function mpc = case4par
mpc.version = '2';
mpc.baseMVA = 100;
mpc.bus = [
\t10\t3\t0\t0\t0\t0\t1\t1.0\t0\t230\t1\t1.1\t0.9;
\t20\t2\t50\t10\t0\t0\t1\t1.0\t0\t230\t1\t1.1\t0.9;
\t30\t1\t90\t30\t0\t0\t1\t1.0\t0\t115\t1\t1.1\t0.9;
\t40\t1\t60\t20\t0\t5\t1\t1.0\t0\t115\t1\t1.1\t0.9;
];
mpc.gen = [
\t10\t50\t0\t300\t-300\t1.04\t100\t1\t250\t10;
\t20\t80\t0\t300\t-300\t1.02\t100\t1\t300\t10;
];
mpc.branch = [
\t10\t20\t0.01\t0.085\t0.176\t250\t250\t250\t0\t0\t1\t-360\t360;
\t10\t20\t0.01\t0.085\t0.176\t250\t250\t250\t0\t0\t1\t-360\t360;
\t20\t10\t0.01\t0.085\t0.176\t250\t250\t250\t0\t0\t1\t-360\t360;
\t30\t20\t0.0\t0.0586\t0\t0\t0\t0\t0.98\t0\t1\t-360\t360;
\t30\t40\t0.017\t0.092\t0.158\t150\t150\t150\t0\t0\t1\t-360\t360;
];
";

#[test]
fn surge_writer_gives_parallel_branches_distinct_circuits() {
    // #915: every branch used to be written with circuit "1", so the two
    // parallel 10-20 lines shared one (from_bus, to_bus, circuit) key.
    let net = parse_str(CASE_PARALLEL_SURGE, "matpower").unwrap().network;
    let surge = emit_value(&net, TargetFormat::SurgeJson).unwrap();
    let doc: Value = serde_json::from_str(&surge.text).unwrap();
    let keys: Vec<(u64, u64, String)> = doc["network"]["branches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|branch| {
            (
                branch["from_bus"].as_u64().unwrap(),
                branch["to_bus"].as_u64().unwrap(),
                branch["circuit"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        keys,
        vec![
            (10, 20, "1".to_owned()),
            (10, 20, "2".to_owned()),
            (20, 10, "3".to_owned()),
            (30, 20, "1".to_owned()),
            (30, 40, "1".to_owned()),
        ]
    );
    let distinct: std::collections::BTreeSet<_> = keys.iter().collect();
    assert_eq!(distinct.len(), keys.len());
    // An unordered bus pair keeps the reversed line distinct even for a
    // consumer that does not orient the key.
    let unordered: std::collections::BTreeSet<_> = keys
        .iter()
        .map(|(from, to, circuit)| ((*from).min(*to), (*from).max(*to), circuit))
        .collect();
    assert_eq!(unordered.len(), keys.len());
}

#[test]
fn surge_writer_keeps_a_captured_source_circuit() {
    // A PSS/E source states its own CKT; the Surge writer keeps it and
    // allocates around it.
    let mut net = parse_str(CASE_PARALLEL_SURGE, "matpower").unwrap().network;
    net.branches_mut()[1]
        .extras
        .insert("id".into(), Value::String("A".into()));
    net.branches_mut()[2]
        .extras
        .insert("id".into(), Value::String("1".into()));
    let surge = emit_value(&net, TargetFormat::SurgeJson).unwrap();
    let doc: Value = serde_json::from_str(&surge.text).unwrap();
    let circuits: Vec<&str> = doc["network"]["branches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|branch| branch["circuit"].as_str().unwrap())
        .collect();
    // Branch 0 takes "1" first, so branch 2's captured "1" is taken and it
    // gets the lowest free id.
    assert_eq!(circuits, vec!["1", "A", "2", "1", "1"]);
}

#[test]
fn surge_reader_keeps_a_stated_circuit_for_a_fresh_write() {
    // The circuit a Surge file states is read into the branch, so a fresh
    // write (and a PSS/E write) replays it instead of renumbering.
    let net = parse_str(CASE_PARALLEL_SURGE, "matpower").unwrap().network;
    let first = emit_value(&net, TargetFormat::SurgeJson).unwrap();
    let mut doc: Value = serde_json::from_str(&first.text).unwrap();
    doc["network"]["branches"][1]["circuit"] = Value::String("B".into());
    let surge = serde_json::to_string(&doc).unwrap();
    let back = parse_str(&surge, "surge-json").unwrap();
    let lines = back.render_diagnostics();
    assert!(
        !lines
            .iter()
            .any(|line| line.contains("READ.SURGE.RETAINED_SOURCE_ONLY")),
        "{lines:?}"
    );
    let back = back.network;
    assert_eq!(
        back.branches()[1].extras.get("id").and_then(Value::as_str),
        Some("B")
    );
    assert_eq!(back.branches()[0].extras.get("id"), None);
    let again = emit_value(&back, TargetFormat::SurgeJson).unwrap();
    let doc: Value = serde_json::from_str(&again.text).unwrap();
    let circuits: Vec<&str> = doc["network"]["branches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|branch| branch["circuit"].as_str().unwrap())
        .collect();
    assert_eq!(circuits, vec!["1", "B", "3", "1", "1"]);
}

fn surge_doc(net: &BalancedNetwork) -> Value {
    let surge = emit_value(net, TargetFormat::SurgeJson).unwrap();
    serde_json::from_str(&surge.text).unwrap()
}

fn surge_bus(doc: &Value, number: u64) -> &Value {
    doc["network"]["buses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|bus| bus["number"].as_u64() == Some(number))
        .unwrap()
}

fn has_legacy_layout_warning(parsed: &Parsed) -> usize {
    parsed
        .render_diagnostics()
        .iter()
        .filter(|line| line.contains("READ.SURGE.LEGACY_LAYOUT"))
        .count()
}

#[test]
fn surge_writer_puts_bus_shunts_on_the_bus_and_charging_once() {
    // #919: case14 bus 9 has Bs = 19 and branch 1-2 has b = 0.0528. The bus
    // shunt used to go only into `fixed_shunts`, which Surge leaves out of its
    // admittance matrix, and the end shunts repeated the halves of b on top
    // of Surge's own b/2.
    let net = parse_file(data("case14.m"), None).unwrap().network;
    let doc = surge_doc(&net);
    let bus9 = surge_bus(&doc, 9);
    assert_close(bus9["shunt_susceptance_mvar"].as_f64().unwrap(), 19.0);
    assert_close(bus9["shunt_conductance_mw"].as_f64().unwrap(), 0.0);
    assert_eq!(doc["network"]["fixed_shunts"], serde_json::json!([]));

    let branch = &doc["network"]["branches"][0];
    assert_eq!(branch["from_bus"], 1);
    assert_eq!(branch["to_bus"], 2);
    assert_close(branch["b"].as_f64().unwrap(), 0.0528);
    for key in [
        "b_shunt_from",
        "b_shunt_to",
        "g_shunt_from",
        "g_shunt_to",
        "g_pi",
    ] {
        assert_eq!(branch[key].as_f64(), Some(0.0), "{key}");
    }
}

#[test]
fn surge_round_trip_keeps_matpower_charging_and_shunts() {
    let net = parse_file(data("case14.m"), None).unwrap().network;
    let surge = emit_value(&net, TargetFormat::SurgeJson).unwrap();
    let parsed = parse_str(&surge.text, "surge-json").unwrap();
    assert_eq!(
        has_legacy_layout_warning(&parsed),
        0,
        "a fresh file is not the legacy layout"
    );
    let back = parsed.network;
    assert_eq!(back.branches().len(), net.branches().len());
    for (a, b) in net.branches().iter().zip(back.branches()) {
        assert_close(b.calc_total_charging_b(), a.calc_total_charging_b());
        assert_eq!(b.charging, None, "a plain pi branch reads back plain");
    }
    assert_eq!(back.shunts().len(), 1);
    assert_eq!(back.shunts()[0].bus, BusId(9));
    assert_close(back.shunts()[0].b, 19.0);

    let matpower = emit_value(&back, TargetFormat::Matpower).unwrap();
    let again = parse_str(&matpower.text, "matpower").unwrap().network;
    assert_close(again.branches()[0].b, 0.0528);
    assert_close(again.shunts()[0].b, 19.0);
}

#[test]
fn surge_branch_with_b_and_zero_end_shunts_keeps_its_charging() {
    // A plain Surge pi branch states its charging in `b` and zero end shunts.
    // The reader used to take the zero end shunts as the whole end charging.
    let text = r#"{
  "format": "surge-json",
  "schema_version": "0.1.0",
  "meta": {"producer": "surge", "profile": "network"},
  "network": {
    "base_mva": 100.0,
    "buses": [
      {"number": 1, "bus_type": "Slack", "base_kv": 230.0},
      {"number": 2, "bus_type": "PQ", "base_kv": 230.0}
    ],
    "branches": [
      {"from_bus": 1, "to_bus": 2, "r": 0.01, "x": 0.1, "b": 0.0528,
       "g_pi": 0.0, "g_shunt_from": 0.0, "b_shunt_from": 0.0,
       "g_shunt_to": 0.0, "b_shunt_to": 0.0, "tap": 1.0, "branch_type": "Line"},
      {"from_bus": 1, "to_bus": 2, "r": 0.01, "x": 0.1, "b": 0.04,
       "g_pi": 0.002, "b_shunt_from": 0.01, "b_shunt_to": 0.0,
       "tap": 1.0, "branch_type": "Line"}
    ]
  }
}"#;
    let parsed = parse_str(text, "surge-json").unwrap();
    assert_eq!(has_legacy_layout_warning(&parsed), 0);
    let net = parsed.network;
    let plain = &net.branches()[0];
    assert_close(plain.calc_total_charging_b(), 0.0528);
    assert_eq!(plain.charging, None);
    // End shunts and g_pi add to the even split at each end.
    let extra = net.branches()[1].charging.unwrap();
    assert_close(extra.b_fr, 0.03);
    assert_close(extra.b_to, 0.02);
    assert_close(extra.g_fr, 0.001);
    assert_close(extra.g_to, 0.001);
    assert_close(net.branches()[1].b, 0.05);

    let matpower = emit_value(&net, TargetFormat::Matpower).unwrap();
    let again = parse_str(&matpower.text, "matpower").unwrap().network;
    assert_close(again.branches()[0].b, 0.0528);

    // And the writer states the same asymmetry back.
    let doc = surge_doc(&net);
    let branch = &doc["network"]["branches"][1];
    assert_close(branch["b"].as_f64().unwrap(), 0.05);
    assert_close(branch["b_shunt_from"].as_f64().unwrap(), 0.005);
    assert_close(branch["b_shunt_to"].as_f64().unwrap(), -0.005);
    assert_close(branch["g_pi"].as_f64().unwrap(), 0.002);
    assert_close(branch["g_shunt_from"].as_f64().unwrap(), 0.0);
}

/// case14 bus 9 and branch 1-2 as PowerIO 0.12.4 wrote them: the bus shunt
/// only in `fixed_shunts`, and each end's whole charging in `b_shunt_*`. The
/// second branch is asymmetric, as a PSS/E source with BI/BJ wrote it.
const SURGE_0124_LAYOUT: &str = r#"{
  "format": "surge-json",
  "schema_version": "0.1.0",
  "meta": {"producer": "surge", "profile": "network"},
  "network": {
    "name": "legacy",
    "base_mva": 100.0,
    "freq_hz": 60.0,
    "buses": [
      {"number": 1, "name": "", "bus_type": "Slack", "base_kv": 0.0, "shunt_conductance_mw": 0.0, "shunt_susceptance_mvar": 0.0},
      {"number": 2, "name": "", "bus_type": "PQ", "base_kv": 0.0, "shunt_conductance_mw": 0.0, "shunt_susceptance_mvar": 0.0},
      {"number": 9, "name": "", "bus_type": "PQ", "base_kv": 0.0, "shunt_conductance_mw": 0.0, "shunt_susceptance_mvar": 0.0}
    ],
    "loads": [],
    "fixed_shunts": [
      {"id": "shunt_1", "bus": 9, "g_mw": 0.0, "b_mvar": 19.0, "in_service": true, "shunt_type": "Capacitor"}
    ],
    "branches": [
      {"from_bus": 1, "to_bus": 2, "circuit": "1", "r": 0.01938, "x": 0.05917, "b": 0.0528, "g_shunt_from": 0.0, "b_shunt_from": 0.0264, "g_shunt_to": 0.0, "b_shunt_to": 0.0264, "tap": 1.0, "phase_shift_rad": 0.0, "in_service": true, "branch_type": "Line", "g_pi": 0.0, "g_mag": 0.0, "b_mag": 0.0},
      {"from_bus": 2, "to_bus": 9, "circuit": "1", "r": 0.01, "x": 0.1, "b": 0.07, "g_shunt_from": 0.01, "b_shunt_from": 0.02, "g_shunt_to": 0.0, "b_shunt_to": 0.05, "tap": 1.0, "phase_shift_rad": 0.0, "in_service": true, "branch_type": "Line", "g_pi": 0.0, "g_mag": 0.0, "b_mag": 0.0}
    ],
    "generators": []
  }
}"#;

#[test]
fn surge_file_written_by_powerio_0124_reads_as_before() {
    let parsed = parse_str(SURGE_0124_LAYOUT, "surge-json").unwrap();
    assert_eq!(
        has_legacy_layout_warning(&parsed),
        2,
        "{:?}",
        parsed.render_diagnostics()
    );
    let net = parsed.network;

    // Same charging as the 0.12.4 reader gave, not doubled.
    let plain = &net.branches()[0];
    assert_close(plain.calc_total_charging_b(), 0.0528);
    assert_eq!(plain.charging, None);
    assert_eq!(
        net.branches()[1].charging,
        Some(BranchCharging::new(0.01, 0.02, 0.0, 0.05))
    );

    // The bus shunt is read once, as an anonymous bus shunt.
    assert_eq!(net.shunts().len(), 1);
    assert_eq!(net.shunts()[0].bus, BusId(9));
    assert_close(net.shunts()[0].b, 19.0);
    assert!(net.uid_is_generated(net.shunts()[0].uid.as_deref()));

    // Written again, it takes the new layout.
    let doc = surge_doc(&net);
    assert_close(
        surge_bus(&doc, 9)["shunt_susceptance_mvar"]
            .as_f64()
            .unwrap(),
        19.0,
    );
    assert_eq!(doc["network"]["fixed_shunts"], serde_json::json!([]));
    assert_eq!(
        doc["network"]["branches"][0]["b_shunt_from"].as_f64(),
        Some(0.0)
    );
}

#[test]
fn surge_shunts_with_identity_keep_their_fixed_shunt_record() {
    // A Surge fixed shunt (or a PSS/E shunt with its own id) keeps a
    // `fixed_shunts` record. Its admittance is also in the bus total, as Surge
    // states it, and reading back does not count it twice. An out of service
    // shunt, which the bus total cannot carry, keeps a record too, and so does a
    // second anonymous shunt on a bus, so two shunts there stay two.
    let mut net = parse_file(data("case14.m"), None).unwrap().network;
    let mut named = powerio_tx::Shunt::new(BusId(9), 0.0, 5.0);
    named.uid = Some("cap_9".into());
    let mut psse = powerio_tx::Shunt::new(BusId(4), 0.0, -3.0);
    psse.extras.insert("id".into(), Value::String("A".into()));
    let mut off = powerio_tx::Shunt::new(BusId(5), 0.0, 7.0);
    off.in_service = false;
    net.shunts_mut()
        .extend([named, psse, off, powerio_tx::Shunt::new(BusId(9), 0.0, 2.0)]);

    let doc = surge_doc(&net);
    let bus_b = |doc: &Value, bus: u64| {
        surge_bus(doc, bus)["shunt_susceptance_mvar"]
            .as_f64()
            .unwrap()
    };
    assert_close(bus_b(&doc, 9), 26.0);
    assert_close(bus_b(&doc, 4), -3.0);
    assert_close(bus_b(&doc, 5), 0.0);
    let records = doc["network"]["fixed_shunts"].as_array().unwrap();
    let summary: Vec<(u64, f64, bool)> = records
        .iter()
        .map(|record| {
            (
                record["bus"].as_u64().unwrap(),
                record["b_mvar"].as_f64().unwrap(),
                record["in_service"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (9, 5.0, true),
            (4, -3.0, true),
            (5, 7.0, false),
            (9, 2.0, true)
        ]
    );
    assert_eq!(records[0]["id"], "cap_9");

    let parsed = parse_str(&serde_json::to_string(&doc).unwrap(), "surge-json").unwrap();
    assert_eq!(has_legacy_layout_warning(&parsed), 0);
    let back = parsed.network;
    assert_eq!(back.shunts().len(), net.shunts().len());
    let total = |net: &BalancedNetwork, bus: usize| -> f64 {
        net.shunts()
            .iter()
            .filter(|shunt| shunt.bus == BusId(bus) && shunt.in_service)
            .map(|shunt| shunt.b)
            .sum()
    };
    assert_close(total(&back, 9), 26.0);
    assert_close(total(&back, 4), -3.0);
    assert_close(total(&back, 5), 0.0);
    assert!(
        back.shunts()
            .iter()
            .any(|shunt| shunt.uid.as_deref() == Some("cap_9"))
    );
    assert!(
        back.shunts()
            .iter()
            .any(|shunt| shunt.bus == BusId(5) && !shunt.in_service)
    );
    // Read and written again, the layout is stable.
    assert_eq!(
        surge_doc(&back)["network"]["fixed_shunts"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
}

#[test]
fn surge_shunts_that_cancel_on_a_bus_each_keep_a_record() {
    // case14's only shunt is bus 9's Bs = 19. A second anonymous shunt there
    // with -19 makes the bus total zero, so every bus in the document states
    // zero. With the +19 left on the bus and only the -19 as a record, the
    // reader took the file for the 0.12.4 layout and lost the +19.
    let shunt_summary = |net: &BalancedNetwork| -> Vec<(usize, f64, bool)> {
        let mut rows: Vec<(usize, f64, bool)> = net
            .shunts()
            .iter()
            .map(|shunt| (shunt.bus.0, shunt.b, shunt.in_service))
            .collect();
        rows.sort_by(|a, b| a.partial_cmp(b).unwrap());
        rows
    };

    let mut net = parse_file(data("case14.m"), None).unwrap().network;
    net.shunts_mut()
        .push(powerio_tx::Shunt::new(BusId(9), 0.0, -19.0));
    let doc = surge_doc(&net);
    assert_close(
        surge_bus(&doc, 9)["shunt_susceptance_mvar"]
            .as_f64()
            .unwrap(),
        0.0,
    );
    let records: Vec<f64> = doc["network"]["fixed_shunts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| record["b_mvar"].as_f64().unwrap())
        .collect();
    assert_eq!(records, vec![19.0, -19.0]);
    let parsed = parse_str(&serde_json::to_string(&doc).unwrap(), "surge-json").unwrap();
    assert_eq!(shunt_summary(&parsed.network), shunt_summary(&net));

    // A named shunt cancelled by an anonymous one: the same rule applies, and
    // with bus 9 nonzero the file takes the current reading.
    let mut net = parse_file(data("case14.m"), None).unwrap().network;
    let mut named = powerio_tx::Shunt::new(BusId(4), 0.0, 5.0);
    named.uid = Some("cap_4".into());
    net.shunts_mut()
        .extend([named, powerio_tx::Shunt::new(BusId(4), 0.0, -5.0)]);
    let doc = surge_doc(&net);
    assert_close(
        surge_bus(&doc, 4)["shunt_susceptance_mvar"]
            .as_f64()
            .unwrap(),
        0.0,
    );
    assert_eq!(doc["network"]["fixed_shunts"].as_array().unwrap().len(), 2);
    let parsed = parse_str(&serde_json::to_string(&doc).unwrap(), "surge-json").unwrap();
    assert_eq!(has_legacy_layout_warning(&parsed), 0);
    assert_eq!(shunt_summary(&parsed.network), shunt_summary(&net));
    assert!(
        parsed
            .network
            .shunts()
            .iter()
            .any(|shunt| shunt.uid.as_deref() == Some("cap_4"))
    );
}

#[test]
fn infers_surge_json_file() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("powerio-surge-{stamp}.json"));
    std::fs::write(&path, SURGE_TINY).unwrap();

    let parsed = parse_file(&path, None).unwrap();
    assert_eq!(parsed.network.source_format(), SourceFormat::SurgeJson);
    let conv = parse_file_and_emit(&path, TargetFormat::Matpower, None).unwrap();
    assert!(conv.text.contains("mpc.branch"));

    let _ = std::fs::remove_file(path);
}

#[test]
fn pypsa_emission_options_run_the_cost_policy_and_report_it() {
    let raw = std::fs::read_to_string(data("psse/case14.raw")).unwrap();
    let net = parse_psse(&raw).unwrap();
    // Every write commits with no replacement, so each takes a fresh target.
    let dir = tmp_dir("write-dir-options");
    let filled_dir = tmp_dir("write-dir-options-filled");

    // Default options are the plain directory write.
    let plain = emit_pypsa_csv_folder(&net, &dir).unwrap();
    assert!(
        !plain
            .diagnostics
            .iter()
            .any(|d| d.code().contains("GEN_COST"))
    );

    let filled = emit_pypsa_csv_folder_with_options(
        &net,
        &filled_dir,
        &EmitOptions {
            missing_gen_cost: MissingGenCostPolicy::zero(),
            gen_cost_patches: Vec::new(),
        },
    )
    .unwrap();
    assert!(
        filled
            .diagnostics
            .iter()
            .any(|d| d.code().contains("GEN_COST")),
        "{filled:#?}"
    );

    // Require refuses the same case.
    let err = emit_pypsa_csv_folder_with_options(
        &net,
        tmp_dir("write-dir-options-require"),
        &EmitOptions {
            missing_gen_cost: MissingGenCostPolicy::Require,
            gen_cost_patches: Vec::new(),
        },
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("gen cost") || err.to_string().contains("cost"),
        "{err:?}"
    );
    assert_eq!(err.category(), powerio_core::ErrorCategory::Data, "{err:?}");

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&filled_dir);
}

#[test]
fn missing_static_var_compensators_are_reported_once_per_target() {
    use powerio_core::{Destination, PioModule};
    use powerio_tx::StaticVarCompensator;

    let mut net = parse_matpower_file(data("case9.m")).unwrap();
    let missing = [
        TargetFormat::PowerModelsJson,
        TargetFormat::PandapowerJson,
        TargetFormat::Pslf,
        TargetFormat::PowerWorld,
        TargetFormat::SurgeJson,
    ];
    let warnings = |diagnostics: &[powerio_tx::Diagnostic]| {
        diagnostics
            .iter()
            .filter(|d| {
                d.code().ends_with(".RECORD_DROPPED")
                    && d.message().contains("static var compensator")
            })
            .count()
    };
    for target in missing {
        assert_eq!(warnings(&emit_value(&net, target).unwrap().diagnostics), 0);
    }
    for (id, limit) in [(2, 0.002), (3, 0.003)] {
        let mut svc = StaticVarCompensator::new(BusId(id), -limit, limit);
        svc.voltage_setpoint_kv = 345.0;
        svc.in_service = id == 2;
        net.static_var_compensators_mut().push(svc);
    }
    for target in missing {
        let out = emit_value(&net, target).unwrap();
        let back = parse_str(&out.text, target.token()).unwrap().network;
        assert!(back.static_var_compensators().is_empty(), "{target}");
        assert_eq!(warnings(&out.diagnostics), 1, "{target}");
        assert!(
            out.diagnostics
                .iter()
                .any(|d| d.message().contains("2 static var compensator")),
            "{target}"
        );
    }
    let pypsa = powerio_tx::__emit_pypsa_csv_with_options(
        &PioModule::new(net.clone()),
        &EmitOptions::default(),
        Destination::memory("out").unwrap(),
    )
    .unwrap();
    assert_eq!(warnings(pypsa.diagnostics()), 1);
    for target in [
        TargetFormat::Psse { rev: 35 },
        TargetFormat::PsseRawx,
        TargetFormat::Xiidm,
        TargetFormat::Jiidm,
    ] {
        let out = emit_value(&net, target).unwrap();
        assert_eq!(warnings(&out.diagnostics), 0, "{target}");
        let back = parse_str(&out.text, target.token()).unwrap().network;
        let devices = back.static_var_compensators();
        assert_eq!(devices.len(), 2, "{target}");
        for expected in net.static_var_compensators() {
            assert!(
                devices.iter().any(|svc| {
                    svc.in_service == expected.in_service
                        && (svc.b_max_siemens - expected.b_max_siemens).abs() < 1e-12
                        && (svc.b_min_siemens - expected.b_min_siemens).abs() < 1e-12
                }),
                "{target}: {devices:?}"
            );
        }
    }
}

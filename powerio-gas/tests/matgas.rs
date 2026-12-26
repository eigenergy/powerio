use powerio_gas::{CompressorReverse, Equipment, read_json, read_matgas, write_json};

const TINY: &str =
    "mgc.units='si';mgc.sound_speed=350;mgc.junction=[1 1e5 5e5 4e5 1 1;2 1e5 5e5 2e5 0 1];";
const PIPE: &str = "mgc.pipe=[10 1 2 .5 20000 .02 0 0 1];";

#[test]
fn pinned_case_matches_gasmodels_0135() {
    let bytes = include_bytes!("data/gasmodels/case-6.m");
    let m = read_matgas(bytes.to_vec()).unwrap();
    let gas = m.value();
    assert_eq!(
        (gas.nodes.len(), gas.links.len(), gas.receipts.len()),
        (6, 6, 1)
    );
    let p = &gas.links[0];
    assert_eq!((&*p.id, &*p.from, &*p.to), ("pipe:1", "5", "2"));
    assert!(
        matches!(p.equipment,Equipment::Pipe{resistance} if (resistance-0.143_991_111_477_540_46).abs()<1e-14)
    );
    assert!(
        matches!(gas.links[5].equipment, Equipment::Compressor{max_ratio,reverse:CompressorReverse::Bypass,..} if (max_ratio-1.35).abs()<1e-12)
    );
    assert!(
        gas.nodes[0]
            .fixed_pressure
            .is_some_and(|p| (p - 40.).abs() < 1e-12)
    );
    assert!((gas.receipts[0].nomination - 500.).abs() < 1e-12);
    assert_eq!(gas.receipts[0].cost_per_kg, Some(1.25));
    assert_eq!(gas.deliveries.len(), 5);
    assert_eq!(gas.transfers.len(), 5);
    for (i, (node, max, bid)) in [
        ("2", 30., 3.),
        ("3", 40., 4.),
        ("4", 20., 5.),
        ("3", 30., 2.5),
        ("4", 10., 3.),
    ]
    .into_iter()
    .enumerate()
    {
        let t = &gas.transfers[i];
        assert_eq!(t.id, format!("transfer:{}", i + 1));
        assert_eq!(t.node, node);
        assert!(t.dispatchable);
        assert!(
            t.nomination.abs() < 1e-12
                && t.min_flow.abs() < 1e-12
                && (t.max_flow - max).abs() < 1e-12
        );
        assert_eq!((t.bid_per_kg, t.offer_per_kg), (Some(bid), Some(2.)));
    }
    assert_eq!((p.min_flow, p.max_flow), (None, None));
    assert!(
        m.diagnostics()
            .iter()
            .any(|d| d.message().contains("compressor:1: operating_cost 10"))
    );
    let source = m.source().unwrap().primary_buffer().unwrap();
    assert_eq!(source.content_bytes(), bytes);
    assert_eq!(read_json(write_json(gas).unwrap()).unwrap().value(), gas);
}

#[test]
fn directional_bounds_follow_source_rows_including_inactive_pipes() {
    let input = format!(
        "{TINY}mgc.pipe=[7 1 2 .5 20000 .02 0 0 0;10 1 2 .5 20000 .02 0 0 1];\n%column_names% flow_max flow_direction flow_min\nmgc.pipe_data=[3 1 1; 600 1 .001];"
    );
    let m = read_matgas(input.into_bytes()).unwrap();
    let link = &m.value().links[0];
    assert_eq!(link.id, "pipe:10");
    assert_eq!((link.min_flow, link.max_flow), (Some(0.001), Some(600.)));
}

#[test]
fn diagnoses_malformed_rows_and_unsupported_equipment() {
    for (table, context) in [
        (
            "mgc.pipe_data=[1];",
            "mgc.pipe_data requires %column_names%",
        ),
        (
            "\n%column_names% flow_max flow_max\nmgc.pipe_data=[1 2];",
            "duplicate",
        ),
        ("mgc.valve=[7 1 2 broken];", "mgc.valve row 7, column 4"),
        (
            "mgc.delivery=[7 2 x 5 2 0 1];",
            "mgc.delivery row 7, column 3",
        ),
        (
            "\n%column_names% flow_min\nmgc.pipe_data=[x];",
            "mgc.pipe_data row pipe:10, column 1",
        ),
    ] {
        let error = read_matgas(format!("{TINY}{PIPE}{table}").into_bytes()).unwrap_err();
        assert_eq!(error.diagnostics()[0].code(), "PARSE.MATGAS.INVALID");
        assert!(error.to_string().contains(context), "{error}");
    }
    for (table, record) in [
        ("resistor", "42 1 2 .1 .5 1"),
        ("ne_pipe", "7 1 2 .5 100 .01 0 0 1"),
        ("storage", "3 1 0 0 0 0 0 0 0 0 0 1"),
    ] {
        let error = read_matgas(format!("{TINY}mgc.{table}=[{record}];").into_bytes()).unwrap_err();
        let code = error.diagnostics()[0].code();
        assert_eq!(code, "READ.MATGAS.UNSUPPORTED_EQUIPMENT");
        assert!(error.to_string().contains(table));
    }
    let inactive = format!("{TINY}mgc.resistor=[42 1 2 .1 .5 0];");
    assert_eq!(
        read_matgas(inactive.into_bytes()).unwrap().diagnostics(),
        []
    );
}

#[test]
fn fallback_matches_gasmodels_despite_nonunit_compressibility() {
    for (constant, expected_r) in [("", 8.314), ("mgc.R=9;", 9.)] {
        let input=TINY.replace("mgc.sound_speed=350;",&format!("mgc.temperature=300;mgc.gas_molar_mass=.02;mgc.compressibility_factor=.8;{constant}"));
        let m = read_matgas(format!("{input}{PIPE}").into_bytes()).unwrap();
        let expected = 16. * (expected_r * 300. / 0.02) * 0.02 * 20000.
            / (std::f64::consts::PI.powi(2) * 0.5_f64.powi(5) * 1e10);
        assert!(
            matches!(m.value().links[0].equipment,Equipment::Pipe{resistance} if (resistance-expected).abs()<1e-12)
        );
    }
}

#[test]
fn traces_device_simplifications_and_pressure_changes() {
    let input = format!(
        "{}{}mgc.valve=[2 1 2 1;9 1 2 0];mgc.regulator=[3 1 2 .7 1 -5 5 1 1;4 1 2 .7 1 -5 5 1 2];",
        TINY.replace("2e5 0", "9e5 0"),
        PIPE.replace("0 0 1", "2e5 0 1")
    );
    let m = read_matgas(input.into_bytes()).unwrap();
    let find_link = |id: &str| m.value().links.iter().find(|l| l.id == id);
    let valve = find_link("valve:2").unwrap();
    assert!(matches!(valve.equipment, Equipment::EqualPressure));
    assert!(find_link("valve:9").is_none());
    let regulator = find_link("regulator:3").unwrap();
    let bounds = (regulator.min_flow, regulator.max_flow);
    assert_eq!(bounds, (Some(0.), Some(5.)));
    assert!(!regulator.allows_reverse());
    assert!(find_link("regulator:4").unwrap().allows_reverse());
    let note = |text: &str| m.diagnostics().iter().any(|d| d.message().contains(text));
    assert!(!note("regulator:4:"));
    for label in [
        "junction:2: clamped",
        "pipe:10: tightened",
        "valve:2: modeled as an open",
        "regulator:3: directionality is forward only",
    ] {
        assert!(note(label), "{label}");
    }
}

#[test]
fn interval_prices_follow_signed_withdrawal_and_elapsed_seconds() {
    let si = "mgc.units='si';mgc.junction=[1 1e5 5e5 4e5 1 1];mgc.transfer=[8 1 -8 10 0 1 1 3 2];";
    let pu = "mgc.units='si';mgc.is_per_unit=1;mgc.base_pressure=1e5;mgc.base_length=500;mgc.base_flow=10;mgc.junction=[1 1 5 4 1 1];mgc.transfer=[8 1 -.8 1 0 1 1 30 20];";
    for input in [si, pu] {
        let m = read_matgas(input.as_bytes().to_vec()).unwrap();
        let t = &m.value().transfers[0];
        assert_eq!((t.bid_per_kg, t.offer_per_kg), (Some(3.), Some(2.)));
        assert!((t.min_flow + 8.).abs() < 1e-12 && (t.max_flow - 10.).abs() < 1e-12);
        for (flow, seconds, expected) in [
            (2.0_f64, 1800., -10800.),
            (0., 3600., 0.),
            (-2., 3600., 14400.),
        ] {
            let cost = seconds
                * ((-flow).max(0.) * t.offer_per_kg.unwrap()
                    - flow.max(0.) * t.bid_per_kg.unwrap());
            assert!((cost - expected).abs() < 1e-12);
        }
    }
}

#[test]
fn explicit_zero_and_one_sided_bounds_survive_json() {
    for (column, bounds) in [
        ("flow_min", (Some(0.), None)),
        ("flow_max", (None, Some(0.))),
    ] {
        let source = format!("{TINY}{PIPE}\n%column_names% {column}\nmgc.pipe_data=[0];");
        let parsed = read_matgas(source.into_bytes()).unwrap();
        let readback = read_json(write_json(parsed.value()).unwrap()).unwrap();
        let link = &readback.value().links[0];
        assert_eq!((link.min_flow, link.max_flow), bounds);
    }
}

#[test]
fn reads_canonical_headers_and_rejects_reordered_columns() {
    let header = "%column_names% id fr_junction to_junction diameter length friction_factor p_min p_max status";
    let good = format!("{TINY}\n{header}\n{PIPE}");
    let expected = read_matgas(format!("{TINY}{PIPE}").into_bytes()).unwrap();
    assert_eq!(
        read_matgas(good.into_bytes()).unwrap().value(),
        expected.value()
    );
    let bad = header.replace("fr_junction to_junction", "to_junction fr_junction");
    let error = read_matgas(format!("{TINY}\n{bad}\n{PIPE}").into_bytes()).unwrap_err();
    assert!(error.to_string().contains("expected canonical columns"));
}

#[test]
fn reports_changed_compressor_bounds_and_omitted_finite_power() {
    let source = format!(
        "{TINY}mgc.compressor=[3 1 2 1 2 1200 -5 5 0 0 0 0 1 0 1;4 1 2 1 2 1e100 0 5 0 0 0 0 1 0 1];"
    );
    let m = read_matgas(source.into_bytes()).unwrap();
    assert_eq!(m.value().links[0].min_flow, Some(0.));
    for (code, text) in [
        ("READ.MATGAS.BOUND", "compressor:3: tightened"),
        ("READ.MATGAS.DEVICE", "shaft power limit 1.2e3"),
    ] {
        assert!(
            m.diagnostics()
                .iter()
                .any(|d| d.code() == code && d.message().contains(text))
        );
    }
    assert!(
        !m.diagnostics()
            .iter()
            .any(|d| d.message().starts_with("compressor:4:") && d.code() != "READ.MATGAS.PRICE")
    );
}

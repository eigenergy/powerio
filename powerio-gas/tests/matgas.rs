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
    assert!(gas.receipts[0].cost_per_kg.is_none());
    assert!(gas.nodes.iter().all(|n| n.withdrawal.abs() < 1e-12));
    assert_eq!(
        m.diagnostics()
            .iter()
            .filter(|d| d.code() == "READ.MATGAS.NOMINATION")
            .count(),
        5
    );
    for text in [
        "transfer:1: bid_price 3",
        "transfer:1: offer_price 2",
        "compressor:1: operating_cost 10",
        "receipt:1: offer_price 1.25",
    ] {
        assert!(
            m.diagnostics().iter().any(|d| d.message().contains(text)),
            "{text}"
        );
    }
    assert_eq!(
        m.source()
            .unwrap()
            .primary_buffer()
            .unwrap()
            .content_bytes(),
        bytes
    );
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
    assert!((link.min_flow - 0.001_f64).abs() < 1e-12 && (link.max_flow - 600.).abs() < 1e-12);
    assert!(
        !m.diagnostics()
            .iter()
            .any(|d| d.code() == "READ.MATGAS.SYNTHESIZED_BOUND")
    );
}

#[test]
fn refuses_ambiguous_columns_and_active_unsupported_equipment() {
    for table in [
        "\n%column_names% id to_junction fr_junction\nmgc.pipe=[4 1 2];",
        "mgc.pipe_data=[1];",
        "\n%column_names% flow_max flow_max\nmgc.pipe_data=[1 2];",
    ] {
        assert!(read_matgas(format!("{TINY}{PIPE}{table}").into_bytes()).is_err());
    }
    for (table, record) in [
        ("resistor", "42 1 2 .1 .5 1"),
        ("ne_pipe", "7 1 2 .5 100 .01 0 0 1"),
        ("storage", "3 1 0 0 0 0 0 0 0 0 0 1"),
    ] {
        let error = read_matgas(format!("{TINY}mgc.{table}=[{record}];").into_bytes()).unwrap_err();
        assert_eq!(
            error.diagnostics()[0].code(),
            "READ.MATGAS.UNSUPPORTED_EQUIPMENT"
        );
        assert!(error.to_string().contains(table));
    }
    let result = read_matgas(format!("{TINY}mgc.resistor=[42 1 2 .1 .5 0];").into_bytes()).unwrap();
    assert!(result.diagnostics().is_empty());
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
        "{}{}mgc.valve=[2 1 2 1];mgc.regulator=[3 1 2 .7 1 -5 5 1 1];",
        TINY.replace("2e5 0", "9e5 0"),
        PIPE.replace("0 0 1", "2e5 0 1")
    );
    let m = read_matgas(input.into_bytes()).unwrap();
    for label in [
        "junction:2: clamped",
        "pipe:10: tightened",
        "valve:2: modeled as an open",
        "regulator:3: source directionality",
    ] {
        assert!(
            m.diagnostics().iter().any(|d| d.message().contains(label)),
            "{label}"
        );
    }
}

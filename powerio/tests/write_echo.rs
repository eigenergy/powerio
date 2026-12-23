//! The byte exact echo tier extends past the two network kinds: any module
//! that retains a source already in the requested format writes it back
//! unchanged, instead of refusing every kind but `BalancedNetwork` and
//! `MulticonductorNetwork` with `REQUEST.WRITE.UNSUPPORTED_VALUE_KIND`.

use std::collections::BTreeMap;

use powerio::{PioValue, deserialize, emit, serialize};
use powerio_core::{Destination, EmittedOutput, Source};

/// A minimal Egret `ModelData` document with `system.time_keys`, so
/// `powerio::parse` routes it to the time series reader instead of the
/// balanced hub. No declared format: the common case for a bare `.json`
/// source (`Source::open`/`Source::from_memory` with no `.with_format`),
/// which is also the reclassify-by-content branch of the echo check.
const EGRET_TIME_SERIES: &str = r#"{
    "elements": {
        "bus": {"1": {"matpower_bustype": "ref", "base_kv": 138.0},
                "2": {"matpower_bustype": "PQ", "base_kv": 138.0}},
        "load": {"load_1": {"bus": "2",
            "p_load": {"data_type": "time_series", "values": [10.0, 20.0]},
            "q_load": 3.0}},
        "generator": {"1": {"bus": "1", "pg": 12.0, "qg": 0.0,
            "p_min": 0.0, "p_max": 50.0, "q_min": -10.0, "q_max": 10.0}},
        "branch": {"1": {"from_bus": "1", "to_bus": "2",
            "resistance": 0.01, "reactance": 0.1, "charging_susceptance": 0.0,
            "rating_long_term": 100.0, "rating_short_term": 100.0,
            "rating_emergency": 100.0, "transformer_phase_shift": 0.0}}
    },
    "system": {"baseMVA": 100.0, "time_keys": ["t1", "t2"]}
}"#;

#[test]
fn a_time_series_kind_echoes_its_retained_source_on_a_same_format_write() {
    let source =
        powerio_core::Source::from_memory("case.json", EGRET_TIME_SERIES.as_bytes().to_vec())
            .unwrap();
    let module = powerio::parse(source).unwrap();
    assert!(
        matches!(
            &module.value(),
            PioValue::TimeSeries(series)
                if series.element_type() == "powerio.BalancedNetwork"
        ),
        "the time_keys document should route to the time series kind"
    );

    let result = emit(
        &module,
        "egret-json",
        Destination::memory("case.json").unwrap(),
    )
    .unwrap();
    let diagnostics = result.diagnostics();
    let EmittedOutput::Memory { artifacts } = result.output() else {
        panic!("memory emission returned a path output");
    };
    let text = std::str::from_utf8(artifacts[0].bytes()).unwrap();
    assert_eq!(
        text, EGRET_TIME_SERIES,
        "the write must echo the source byte for byte"
    );
    assert_eq!(diagnostics, []);
}

#[test]
fn a_time_series_kind_still_refuses_a_format_its_retained_source_is_not() {
    let source =
        powerio_core::Source::from_memory("case.json", EGRET_TIME_SERIES.as_bytes().to_vec())
            .unwrap();
    let module = powerio::parse(source).unwrap();

    let error = emit(&module, "matpower", Destination::memory("case.m").unwrap()).unwrap_err();
    assert_eq!(
        error.info().map(|info| info.code),
        Some("REQUEST.EMIT.UNSUPPORTED_VALUE_TYPE")
    );
}

/// #646: a PMD multinetwork ENGINEERING document (PMD's `make_multinetwork`
/// output) parses to one multiconductor network per time step rather than an
/// empty network, and a PMD write echoes it.
#[test]
fn a_pmd_multinetwork_document_parses_to_a_time_series_and_echoes() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/data/dist/pmd/case3_balanced_multinetwork.json"
    );
    let module = powerio::parse(Source::open(path).unwrap()).unwrap();
    let PioValue::TimeSeries(series) = module.value() else {
        panic!("expected a time series, got {}", module.value().type_name());
    };
    assert_eq!(series.element_type(), "powerio.MulticonductorNetwork");
    assert_eq!(series.len(), 2);
    for (_, value) in series.iter() {
        let PioValue::MulticonductorNetwork(net) = value else {
            panic!("expected a network, got {}", value.type_name());
        };
        assert_eq!(net.buses().len(), 3);
        assert_eq!(net.lines().len(), 2);
        assert_eq!(net.loads().len(), 3);
        assert_eq!(net.sources().len(), 1);
    }

    let result = emit(
        &module,
        "pmd-json",
        Destination::memory("case.json").unwrap(),
    )
    .unwrap();
    let EmittedOutput::Memory { artifacts } = result.output() else {
        panic!("memory emission returned a path output");
    };
    assert_eq!(artifacts[0].bytes(), std::fs::read(path).unwrap());
}

fn memory_directory(result: &powerio_core::EmitResult) -> BTreeMap<String, Vec<u8>> {
    let EmittedOutput::Memory { artifacts } = result.output() else {
        panic!("a memory destination must return memory artifacts");
    };
    artifacts
        .iter()
        .map(|artifact| {
            (
                artifact.name().as_str().to_owned(),
                artifact.bytes().to_vec(),
            )
        })
        .collect()
}

fn memory_text(result: &powerio_core::EmitResult) -> &str {
    let EmittedOutput::Memory { artifacts } = result.output() else {
        panic!("a memory destination must return memory artifacts");
    };
    assert_eq!(artifacts.len(), 1, "a text target emits one artifact");
    std::str::from_utf8(artifacts[0].bytes()).expect("a text target emits UTF-8")
}

#[test]
fn serialized_module_emits_matpower_semantically_and_reserializes_exactly() {
    let case = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/data/case9.m");
    let original = powerio::parse(Source::open(case).unwrap()).expect("case9 parses");
    let stored = serialize(&original, Destination::memory("case.pio.json").unwrap())
        .expect("module serializes");
    let stored_text = memory_text(&stored).to_owned();
    let source = Source::from_memory("case.pio.json", stored_text.as_bytes().to_vec()).unwrap();
    let module = deserialize(source).expect("PowerIO IR deserializes");

    let exact = serialize(&module, Destination::memory("copy.pio.json").unwrap())
        .expect("module reserializes");
    assert_eq!(memory_text(&exact), stored_text);

    let result = emit(&module, "matpower", Destination::memory("case.m").unwrap())
        .expect("stored balanced module emits MATPOWER");
    let matpower = memory_text(&result);
    assert!(matpower.contains("mpc.baseMVA"), "{matpower}");
    assert_ne!(matpower, stored_text);
    let source = Source::from_memory("roundtrip.m", matpower.as_bytes().to_vec()).unwrap();
    powerio::parse_with_options(
        source,
        &powerio::ParseOptions::default().format("matpower").unwrap(),
    )
    .expect("emitted MATPOWER parses");
}

#[test]
fn a_pypsa_network_time_series_emits_its_complete_directory_byte_exactly() {
    const FILES: [(&str, &[u8]); 7] = [
        ("network.csv", b"name\nseries\n"),
        ("buses.csv", b"name,v_nom\nB1,138.0\nB2,138.0\n"),
        ("loads.csv", b"name,bus,p_set,q_set\nL1,B2,5.0,1.0\n"),
        (
            "generators.csv",
            b"name,bus,control,p_nom,p_set\nG1,B1,Slack,100.0,12.0\n",
        ),
        ("snapshots.csv", b",snapshot\n0,now\n1,later\n"),
        ("loads-p_set.csv", b"snapshot,L1\nnow,10.0\nlater,20.0\n"),
        // Outside the electrical profile and not decoded by the reader. The
        // same format echo still owns the complete source inventory, including
        // nested binary artifacts.
        ("extras/vendor.bin", b"\0\xffpowerio\r\n"),
    ];

    let root = tempfile::tempdir().unwrap();
    let source_dir = root.path().join("source");
    std::fs::create_dir_all(source_dir.join("extras")).unwrap();
    for (name, bytes) in FILES {
        std::fs::write(source_dir.join(name), bytes).unwrap();
    }

    let module = powerio::parse_with_options(
        Source::open(&source_dir).unwrap(),
        &powerio::ParseOptions::default()
            .format("pypsa-csv")
            .unwrap(),
    )
    .expect("the PyPSA series parses");
    assert!(matches!(
        &module.value(),
        PioValue::TimeSeries(series)
            if series.element_type() == "powerio.BalancedNetwork"
    ));
    assert_eq!(
        module
            .source()
            .and_then(Source::format)
            .map(powerio_core::FormatId::as_str),
        Some("pypsa-csv")
    );

    let result = emit(&module, "pypsa-csv", Destination::memory("copy").unwrap())
        .expect("same format directory emission succeeds");
    assert_eq!(result.diagnostics(), []);

    let actual = memory_directory(&result);
    let expected: BTreeMap<_, _> = FILES
        .into_iter()
        .map(|(name, bytes)| (format!("copy/{name}"), bytes.to_vec()))
        .collect();
    assert_eq!(actual, expected);
}

#[cfg(feature = "gridfm")]
#[test]
fn a_gridfm_scenario_set_emits_its_complete_directory_byte_exactly() {
    let case = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/data/case9.m");
    let base = powerio_tx::parse(Source::open(case).unwrap())
        .expect("case9 parses")
        .into_value();
    let mut varied = base.clone();
    varied.loads_mut()[0].p += 5.0;
    let snapshots = [
        powerio_matrix::GridfmSnapshot::new(&base, 3),
        powerio_matrix::GridfmSnapshot::new(&varied, 4),
    ];
    let source_root = tempfile::tempdir().unwrap();
    powerio_matrix::emit_gridfm_batch(
        &snapshots,
        source_root.path(),
        &powerio_matrix::GridfmOptions::default(),
    )
    .expect("the GridFM fixture writes");

    let module = powerio::parse_with_options(
        Source::open(source_root.path()).unwrap(),
        &powerio::ParseOptions::default().format("gridfm").unwrap(),
    )
    .expect("the GridFM dataset parses");
    assert!(matches!(
        &module.value(),
        PioValue::ScenarioSet(set)
            if set.element_type() == "powerio.BalancedNetwork"
    ));
    let retained = module
        .source()
        .expect("the parsed module retains its source");
    let expected: BTreeMap<_, _> = retained
        .entry_names()
        .unwrap()
        .into_iter()
        .map(|name| {
            let bytes = retained.buffer(&name).unwrap().bytes().to_vec();
            (format!("copy/{}", name.as_str()), bytes)
        })
        .collect();

    let result = emit(&module, "gridfm", Destination::memory("copy").unwrap())
        .expect("same format directory emission succeeds");
    assert_eq!(result.diagnostics(), []);
    assert_eq!(memory_directory(&result), expected);
}

#[cfg(feature = "gridfm")]
#[test]
fn canonical_gridfm_emission_reports_detected_projection_changes() {
    let case = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/data/case9.m");
    let module = powerio::parse(Source::open(case).unwrap()).expect("case9 parses");
    let result = emit(&module, "gridfm", Destination::memory("case9").unwrap())
        .expect("GridFM emission succeeds");
    let diagnostics = powerio_core::render_diagnostics(result.diagnostics());

    assert!(
        diagnostics
            .iter()
            .any(|line| line.contains("EMIT.GRIDFM.FIELD_DROPPED") && line.contains("area, zone")),
        "missing GridFM bus metadata diagnostic: {diagnostics:?}"
    );
    assert!(
        diagnostics.iter().any(|line| {
            line.contains("EMIT.GRIDFM.VALUE_DEFAULTED") && line.contains("no stated solution")
        }),
        "missing GridFM branch flow diagnostic: {diagnostics:?}"
    );
}

#[test]
fn an_edit_in_place_stops_the_echo_and_serializes_the_value() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/data/case9.m");
    let original = std::fs::read_to_string(path).unwrap();
    let mut module = powerio::parse(path).unwrap();
    assert!(module.source().is_some(), "the parse retains its source");

    let PioValue::BalancedNetwork(network) = module.value_mut() else {
        panic!("case9 must parse as a balanced network");
    };
    network.loads_mut()[0].p = 12345.0;
    assert!(
        module.source().is_none(),
        "taking the value for an edit drops the retained source"
    );

    let result = emit(&module, "matpower", Destination::memory("out.m").unwrap()).unwrap();
    let text = memory_text(&result);
    assert_ne!(
        text, original,
        "a same format write serializes the edited value"
    );
    assert!(text.contains("12345"), "the edit reaches the written case");
    assert_ne!(
        result.fidelity(),
        powerio_core::Fidelity::ExactSameFormat,
        "an edited module cannot claim its source bytes"
    );
}

/// A replay-preserving adapter may wrap an edited module, but it must
/// never restore the original bytes. Check the actual native readback.
#[test]
fn semantic_edits_reach_the_load_at_bus_five() {
    use powerio::{BusId, Fidelity, HistoryEntry, HistoryId, HistoryKind};
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/data/case9.m");
    let base = powerio::parse(path).unwrap();
    let change = |value: &mut PioValue| {
        let PioValue::BalancedNetwork(net) = value else {
            panic!("expected case9")
        };
        let load = net
            .loads_mut()
            .iter_mut()
            .find(|l| l.bus == BusId(5))
            .unwrap();
        assert!((load.p - 90.0).abs() < 1e-12);
        load.p = 107.0;
    };
    let history = || {
        HistoryEntry::new(
            HistoryId::new("bus5").unwrap(),
            HistoryKind::Edit,
            "increase active demand at bus 5",
        )
        .unwrap()
    };
    let mut direct = base.clone();
    change(direct.value_mut());
    let mut staged = base.clone();
    let mut candidate = staged.stage_edit();
    change(candidate.value_mut());
    candidate
        .commit(base.producer().clone(), history())
        .unwrap();
    let derived = base
        .clone()
        .derive_value(base.producer().clone(), history(), |mut value| {
            change(&mut value);
            value
        })
        .unwrap();
    let mut cancelled = base.clone();
    change(cancelled.stage_edit().value_mut());
    let replay = emit(
        &cancelled,
        "matpower",
        Destination::memory("copy.m").unwrap(),
    )
    .unwrap();
    assert_eq!(replay.fidelity(), Fidelity::ExactSameFormat);
    assert_eq!(memory_text(&replay), std::fs::read_to_string(path).unwrap());
    for module in [direct, staged, derived] {
        let module = module
            .map_value(Box::new)
            .try_map_value(|value| Ok::<_, ()>(*value))
            .unwrap();
        assert!(module.source().is_none());
        let written = emit(
            &module,
            "matpower",
            Destination::memory("edited.m").unwrap(),
        )
        .unwrap();
        assert_ne!(written.fidelity(), Fidelity::ExactSameFormat);
        let parsed = powerio::parse(
            Source::from_memory("edited.m", memory_text(&written).as_bytes()).unwrap(),
        )
        .unwrap();
        let PioValue::BalancedNetwork(net) = parsed.value() else {
            panic!("expected case9")
        };
        let p = net.loads().iter().find(|l| l.bus == BusId(5)).unwrap().p;
        assert!((p - 107.0).abs() < 1e-12, "bus 5 read back as {p} MW");
    }
}

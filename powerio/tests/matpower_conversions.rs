//! Unit conversions affect interpreted values, never retained source bytes.
use powerio::{BalancedNetwork, PioModule, PioValue, emit, parse};
use powerio_core::{Destination, EmitResult, EmittedOutput, Source};

const CASE33BW: &[u8] = include_bytes!("../../tests/data/case33bw.m");

fn network(module: &PioModule<PioValue>) -> &BalancedNetwork {
    let PioValue::BalancedNetwork(net) = module.value() else {
        panic!("expected a balanced network");
    };
    net
}

fn bytes(result: &EmitResult) -> &[u8] {
    let EmittedOutput::Memory { artifacts } = result.output() else {
        panic!("expected memory output");
    };
    assert_eq!(artifacts.len(), 1);
    artifacts[0].bytes()
}

fn case33bw() -> PioModule<PioValue> {
    parse(Source::from_memory("case33bw.m", CASE33BW.to_vec()).unwrap()).unwrap()
}

fn verify_values(module: &PioModule<PioValue>, demand_mw: f64) {
    let net = network(module);
    assert!((net.loads().iter().map(|load| load.p).sum::<f64>() - demand_mw).abs() < 1e-12);
    assert!((net.loads().iter().map(|load| load.q).sum::<f64>() - 2.3).abs() < 1e-12);
    let zbase = 12.66_f64.powi(2) / 10.0;
    assert!((net.branches()[0].r - 0.0922 / zbase).abs() < 1e-12);
    assert!((net.branches()[0].x - 0.047 / zbase).abs() < 1e-12);
}

#[test]
fn conversion_and_unchanged_source_echo_are_independent() {
    for source in [
        CASE33BW.to_vec(),
        String::from_utf8(CASE33BW.to_vec())
            .unwrap()
            .replace('\n', "\r\n")
            .into_bytes(),
    ] {
        let module = parse(Source::from_memory("case33bw.m", source.clone()).unwrap()).unwrap();
        assert_eq!(module.diagnostics(), []);
        verify_values(&module, 3.715);
        let result = emit(&module, "matpower", Destination::memory("echo.m").unwrap()).unwrap();
        assert_eq!(bytes(&result), source);
        let reparsed =
            parse(Source::from_memory("echo.m", bytes(&result).to_vec()).unwrap()).unwrap();
        verify_values(&reparsed, 3.715);
        assert_eq!(reparsed.diagnostics(), []);
    }
}

#[test]
fn cross_format_and_edited_matpower_exports_do_not_double_convert() {
    let mut module = case33bw();
    let result = emit(
        &module,
        "powermodels",
        Destination::memory("case.json").unwrap(),
    )
    .unwrap();
    let roundtrip =
        parse(Source::from_memory("case.json", bytes(&result).to_vec()).unwrap()).unwrap();
    verify_values(&roundtrip, 3.715);

    let PioValue::BalancedNetwork(net) = module.value_mut() else {
        unreachable!()
    };
    net.loads_mut()[0].p += 0.1;
    assert!(module.source().is_none());
    let result = emit(
        &module,
        "matpower",
        Destination::memory("canonical.m").unwrap(),
    )
    .unwrap();
    let text = std::str::from_utf8(bytes(&result)).unwrap();
    assert!(!text.contains("idx_bus"));
    assert!(!text.contains("Vbase"));
    assert!(!text.contains("mpc.bus(:,"));
    let roundtrip =
        parse(Source::from_memory("canonical.m", bytes(&result).to_vec()).unwrap()).unwrap();
    verify_values(&roundtrip, 3.815);
    assert_eq!(roundtrip.diagnostics(), []);
}

#[test]
fn unsupported_postprocessing_remains_visible_at_the_facade() {
    let mutation = "mpc.bus(:, 3) = unknown();";
    let mut source = CASE33BW.to_vec();
    source.extend_from_slice(mutation.as_bytes());
    let module = parse(Source::from_memory("unsupported.m", source.clone()).unwrap()).unwrap();
    assert!(
        (network(&module)
            .loads()
            .iter()
            .map(|load| load.p)
            .sum::<f64>()
            - 3715.0)
            .abs()
            < 1e-10
    );
    assert!((network(&module).branches()[0].r - 0.0922).abs() < 1e-14);
    assert_eq!(module.diagnostics().len(), 3);
    for diagnostic in module.diagnostics() {
        assert_eq!(diagnostic.code(), "READ.MATPOWER.INDEXED_ASSIGNMENT");
        assert_eq!(
            diagnostic.severity(),
            powerio_core::DiagnosticSeverity::Warning
        );
        assert_ne!(diagnostic.spans(), []);
    }
    let span = &module.diagnostics()[2].spans()[0];
    assert_eq!(span.byte_start(), CASE33BW.len() as u64);
    assert_eq!(span.byte_end(), source.len() as u64);
    let result = emit(&module, "matpower", Destination::memory("echo.m").unwrap()).unwrap();
    assert_eq!(bytes(&result), source);

    let case = "mpc.version = '2';\n\
        mpc.baseMVA = 100;\n\
        mpc.bus = [1 3 0 0 0 0 1 1 0 132 1 1.1 0.9; 2 1 10 2 0 0 1 1 0 132 1 1.1 0.9];\n\
        \t mpc.gen = [1 10 2 40 -40 1 100 1 100 0];\n\
        mpc.branch = [1 2 0.001 0.01 0.01 100 110 120 0 0 1 -30 30];\n\
        % mpc.sssc = [];\n";
    let currents = "mpc.branch_currents = [80;];";
    let sssc = "mpc.sssc = [1 2 0 0.005 0 20 20 20 1 -0.02 0.02;];";
    for (source, omitted) in [
        (case.to_owned(), vec![]),
        (
            format!("{case}%column_names% c_rating_a\n{currents}\n"),
            vec![("branch_currents", currents)],
        ),
        (format!("{case}{sssc}\n"), vec![("sssc", sssc)]),
        (
            format!("{case}%column_names% c_rating_a\n{currents}\n{sssc}\n"),
            vec![("branch_currents", currents), ("sssc", sssc)],
        ),
    ] {
        let module =
            parse(Source::from_memory("tiny.m", source.as_bytes().to_vec()).unwrap()).unwrap();
        let replay = emit(&module, "matpower", Destination::memory("echo.m").unwrap()).unwrap();
        assert_eq!(bytes(&replay), source.as_bytes());
        assert_eq!(replay.diagnostics(), []);
        let fresh = emit(
            &module,
            "powermodels-json",
            Destination::memory("tiny.json").unwrap(),
        )
        .unwrap();
        let data: serde_json::Value = serde_json::from_slice(bytes(&fresh)).unwrap();
        assert_eq!(data["branch"].as_object().unwrap().len(), 1);
        assert_eq!(data["branch"]["1"]["rate_a"].as_f64(), Some(1.0));
        assert!(data.get("sssc").is_none());
        assert!(data["branch"]["1"].get("c_rating_a").is_none());
        assert_eq!(module.diagnostics().len(), omitted.len());
        assert_eq!(fresh.diagnostics().len(), omitted.len());
        for (i, (field, statement)) in omitted.iter().enumerate() {
            let read = &module.diagnostics()[i];
            assert_eq!(read.code(), "READ.MATPOWER.RETAINED_SOURCE_ONLY");
            assert_eq!(read.details()["field"], *field);
            let span = &read.spans()[0];
            assert_eq!(
                &source[span.byte_start() as usize..span.byte_end() as usize],
                *statement
            );
            let loss = &fresh.diagnostics()[i];
            assert_eq!(loss.code(), "EMIT.POWERMODELS.EXTRAS_DROPPED");
            assert_eq!(loss.details()["field"], *field);
            assert!(loss.message().contains(&format!("mpc.{field}")));
        }
        let ir =
            powerio::serialize(&module, Destination::memory("tiny.pio.json").unwrap()).unwrap();
        let restored = powerio::deserialize(
            Source::from_memory("tiny.pio.json", bytes(&ir).to_vec()).unwrap(),
        )
        .unwrap();
        let again = emit(
            &restored,
            "powermodels-json",
            Destination::memory("fresh.json").unwrap(),
        )
        .unwrap();
        assert_eq!(again.diagnostics(), fresh.diagnostics());
        assert_eq!(bytes(&again), bytes(&fresh));
    }
}

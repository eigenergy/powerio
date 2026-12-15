use powerio_core::{DiagnosticSeverity, Source};
use powerio_dist::{DssSimulationImportOptions, DssSimulationMode, extract_dss_simulation, parse};

const MISMATCH: &str = "READ.DSS.SOURCE_FREQUENCY_MISMATCH";

// Loaded 11 kV feeder from #968. The source EMF is upstream of its series impedance.
fn feeder(options: &str) -> String {
    format!(
        "Clear\nNew Circuit.t basekv=11 phases=3 bus1=b1\n{options}\n\
         New Line.l1 bus1=b1 bus2=b2 phases=3 r1=0.1 x1=0.1 r0=0.3 x0=0.3 length=1 units=km\n\
         New Load.ld bus1=b2 phases=3 kv=11 kw=100 kvar=10\nSolve\n"
    )
}

fn master_at_50_hz(deck: String) -> Source {
    Source::from_memory(
        "master.dss",
        "Set DefaultBaseFrequency=50\nRedirect feeder/Master.dss".as_bytes(),
    )
    .unwrap()
    .with_named_buffer("feeder/Master.dss", deck.into_bytes())
    .unwrap()
}

#[test]
#[allow(
    clippy::float_cmp,
    reason = "frequency settings and suppressed voltages are exact"
)]
fn late_frequency_settings_preserve_the_native_source_snapshot() {
    for options in [
        "Set BaseFrequency=50",
        "Set DefaultBaseFrequency=50",
        "Set BaseFrequency=50\nSet DefaultBaseFrequency=50",
    ] {
        let deck = feeder(options);
        let cold = parse(Source::from_memory("feeder.dss", deck.as_bytes()).unwrap()).unwrap();
        assert_eq!(cold.value().base_frequency(), 50.0);
        assert_eq!(cold.value().sources()[0].v_magnitude, [0.0; 3]);
        let mut mismatches = cold.diagnostics().iter().filter(|d| d.code() == MISMATCH);
        let finding = mismatches.next().expect("off-frequency source warning");
        assert_eq!(finding.severity(), DiagnosticSeverity::Warning);
        assert_eq!(finding.details()["source"], "source");
        assert_eq!(finding.details()["source_frequency_hz"], 60.0);
        assert_eq!(finding.details()["solution_frequency_hz"], 50.0);
        assert!(
            finding
                .suggested_action()
                .unwrap()
                .contains("DefaultBaseFrequency=50")
        );
        assert!(mismatches.next().is_none());

        // A wrapper also works for third-party feeders that start with Clear.
        let warm = parse(master_at_50_hz(deck)).unwrap();
        assert_eq!(warm.value().base_frequency(), 50.0);
        let source = &warm.value().sources()[0];
        let turn = std::f64::consts::TAU / 3.0;
        for (phase, angle) in [0.0, -turn, turn].into_iter().enumerate() {
            assert!((source.v_magnitude[phase] - 11_000.0 / 3.0_f64.sqrt()).abs() < 1e-8);
            assert!((source.v_angle[phase] - angle).abs() < 1e-9);
        }
        assert!(warm.diagnostics().iter().all(|d| d.code() != MISMATCH));
    }
}

#[test]
fn only_enabled_sources_with_a_suppressed_emf_warn() {
    let deck = feeder(
        "Set BaseFrequency=50\nEdit Vsource.source frequency=50\n\
         New Vsource.near bus1=b1 frequency=50.0005 basefreq=60\n\
         New Vsource.split bus1=b2 bus2=return.1.2.3 frequency=50.002\n\
         New Vsource.zero bus1=b1 frequency=60 pu=0\n\
         New Vsource.off bus1=b1 frequency=60 enabled=no",
    );
    let module = parse(Source::from_memory("sources.dss", deck.as_bytes()).unwrap()).unwrap();
    let warnings: Vec<_> = module
        .diagnostics()
        .iter()
        .filter(|d| d.code() == MISMATCH)
        .collect();
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].details()["source"], "split");
    for name in ["source", "near"] {
        let source = module
            .value()
            .sources()
            .iter()
            .find(|s| s.name == name)
            .unwrap();
        assert!(source.v_magnitude.iter().all(|&v| v > 0.0));
    }
}

#[test]
fn a_refused_sibling_include_names_the_fatal_error_alongside_the_frequency_warning() {
    let deck = feeder("Set BaseFrequency=50\nRedirect ../shared/loads.dss");
    let error = parse(Source::from_memory("Master.dss", deck.as_bytes()).unwrap()).unwrap_err();
    assert_eq!(error.diagnostics()[0].code(), "PARSE.DIST.SOURCE_MALFORMED");
    assert!(error.to_string().contains("READ.DSS.INCLUDE_REFUSED"));
    assert!(error.to_string().contains("../shared/loads.dss"));
    assert!(error.diagnostics().iter().any(|d| d.code() == MISMATCH));

    let master = master_at_50_hz(deck)
        .with_named_buffer(
            "shared/loads.dss",
            "New Load.shared bus1=b2 phases=3 kv=11 kw=10".as_bytes(),
        )
        .unwrap();
    let module = parse(master).unwrap();
    assert!(
        module
            .value()
            .loads()
            .iter()
            .any(|load| load.name == "shared")
    );
    assert!(module.diagnostics().iter().all(|d| d.code() != MISMATCH));
}

#[test]
fn daily_import_keeps_the_source_state_and_warns_only_for_the_cold_start() {
    let deck = feeder("Set BaseFrequency=50\nSet Mode=Daily ControlMode=Off");
    let cold = Source::from_memory("feeder.dss", deck.as_bytes()).unwrap();
    for (source, suppressed) in [(cold, true), (master_at_50_hz(deck), false)] {
        let (simulation, findings) =
            extract_dss_simulation(&source, &DssSimulationImportOptions::default()).unwrap();
        assert_eq!(simulation.mode, DssSimulationMode::Daily);
        assert_eq!(
            findings.iter().filter(|d| d.code() == MISMATCH).count(),
            usize::from(suppressed)
        );
        let expected = if suppressed {
            0.0
        } else {
            11_000.0 / 3.0_f64.sqrt()
        };
        let voltages = &simulation.network.sources()[0].v_magnitude;
        assert_eq!(voltages.len(), 3);
        assert!(voltages.iter().all(|v| (v - expected).abs() < 1e-8));
    }
}

#[test]
fn daily_import_names_a_refused_include_even_with_a_frequency_warning() {
    let deck = feeder(
        "Set BaseFrequency=50\nSet Mode=Daily ControlMode=Off\nRedirect ../shared/loads.dss",
    );
    let source = Source::from_memory("feeder.dss", deck.as_bytes()).unwrap();
    let err = extract_dss_simulation(&source, &DssSimulationImportOptions::default()).unwrap_err();
    assert!(err.diagnostics().iter().any(|d| d.code() == MISMATCH));
    assert!(
        err.to_string().contains("READ.DSS.INCLUDE_REFUSED"),
        "{err}"
    );
    assert!(err.to_string().contains("../shared/loads.dss"));
}

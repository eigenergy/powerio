use std::fmt::Write as _;

use powerio_core::{SimulationDuration, SimulationInstant, Source};
use powerio_dist::{
    DistProfileMeaning, DistProfilePrecision, DssReadLimits, DssShapeClass,
    DssSimulationImportOptions, DssSimulationMode, LoadLawQualificationPolicy,
    extract_dss_simulation, parse, project_fixed_state_network,
};

#[test]
fn refused_circuit_redirect_keeps_the_first_error_and_all_read_diagnostics() {
    let source = Source::from_memory(
        "wrapper.dss",
        b"Redirect missing.dss\nRedirect ../shared/Master.dss\n".as_slice(),
    )
    .unwrap();
    let error =
        extract_dss_simulation(&source, &DssSimulationImportOptions::default()).unwrap_err();
    let message = error.to_string();
    assert!(message.contains("no `New Circuit`"), "{message}");
    assert!(message.contains("READ.DSS.INCLUDE_REFUSED"), "{message}");
    assert!(message.contains("../shared/Master.dss"), "{message}");
    assert_eq!(
        error
            .diagnostics()
            .iter()
            .map(powerio_core::Diagnostic::code)
            .collect::<Vec<_>>(),
        [
            "READ.DSS.SIMULATION_UNSUPPORTED",
            "READ.DSS.INCLUDE_LOAD_FAILED",
            "READ.DSS.INCLUDE_REFUSED",
        ]
    );
    assert!(error.retained_source().is_some());
}

#[test]
fn all_four_sequential_modes_import_and_ordinary_parse_remains_static() {
    let base_circuit = "\
new circuit.c basekv=0.4156921938 pu=1.0 phases=3 bus1=src.1.2.3 r1=0.01 x1=0.05 r0=0.02 x0=0.08
new loadshape.sd npts=4 minterval=15 mult=[0.2 0.4 0.6 0.8]
new loadshape.sy npts=2 interval=1 mult=[0.5 0.9]
new loadshape.su npts=3 sinterval=30 mult=[0.1 0.3 0.7]
new growthshape.g1 npts=2 year=[1 3] mult=[1.05 1.10]
new load.l1 phases=1 bus1=src.1 kv=0.24 kva=100 pf=0.8 model=1 daily=sd yearly=sy duty=su growth=g1
";

    for (commands, exp_mode, exp_class, exp_dt_s, exp_n, exp_t0_s) in [
        (
            "set stepsize=120s number=7\nset mode=daily controlmode=off\nsolve\n",
            DssSimulationMode::Daily,
            DssShapeClass::Daily,
            3_600,
            24,
            0,
        ),
        (
            "set mode=yearly\nset controlmode=off stepsize=15m number=96 year=2\nsolve\n",
            DssSimulationMode::Yearly,
            DssShapeClass::Yearly,
            900,
            96,
            0,
        ),
        (
            // Dutycycle preserves earlier `number=7`, resets stepsize=1s and controlmode=time;
            // setting controlmode=off AFTER mode=dutycycle makes it valid!
            "set number=7 controlmode=off\nset mode=dutycycle\nset controlmode=off\nsolve\n",
            DssSimulationMode::Dutycycle,
            DssShapeClass::Duty,
            1,
            7,
            0,
        ),
        (
            "set mode=time controlmode=off loadshapeclass=daily time=(2, 300) stepsize=30m number=4\nsolve\n",
            DssSimulationMode::Time,
            DssShapeClass::Daily,
            1_800,
            4,
            7_500,
        ),
    ] {
        let deck = format!("{base_circuit}{commands}");
        let src = Source::from_memory("sim.dss", deck.as_bytes()).unwrap();

        // Ordinary static `parse` refuses non-snapshot modes and never claims to solve!
        assert!(parse(src.clone()).is_err());

        let (sim, _diags) =
            extract_dss_simulation(&src, &DssSimulationImportOptions::default()).unwrap();
        assert_eq!(sim.mode, exp_mode);
        assert_eq!(sim.shape_class, exp_class);
        assert_eq!(sim.step, SimulationDuration::new(exp_dt_s, 0).unwrap());
        assert_eq!(sim.step_count, exp_n);
        assert_eq!(
            sim.initial_time,
            SimulationInstant::from_parts(exp_t0_s, 0).unwrap()
        );
        assert!(sim.controls_off);
        assert!(!sim.control_mode_override_recorded);
        assert!(sim.capability_report.is_qualified());
        assert!((sim.bindings[0].base_kw - 80.0).abs() < 1e-9);
        assert!((sim.bindings[0].base_kvar - 60.0).abs() < 1e-9);
    }
}

#[test]
fn non_off_controlmode_requires_explicit_override_and_records_it() {
    let deck = "\
new circuit.c basekv=0.4156921938 pu=1.0 phases=3 bus1=src.1.2.3
new transformer.t1 phases=3 windings=2 buses=[src.1.2.3 lv.1.2.3.0] conns=[wye wye] kvs=[0.4156921938 0.4156921938] kvas=[500 500] xhl=4
new regcontrol.r1 transformer=t1 winding=2 vreg=120 ptratio=2
new load.l1 phases=1 bus1=src.1 kv=0.24 kw=50 kvar=20 model=1
set controlmode=off
set mode=dutycycle
solve
";
    let src = Source::from_memory("duty_ctrl.dss", deck.as_bytes()).unwrap();
    // `mode=dutycycle` resets `controlmode=time` AFTER `set controlmode=off`!
    let err = extract_dss_simulation(&src, &DssSimulationImportOptions::default()).unwrap_err();
    assert!(err.to_string().contains("controlmode"), "{err}");
    assert!(err.to_string().contains("regcontrol.r1"), "{err}");

    let (sim, diags) = extract_dss_simulation(
        &src,
        &DssSimulationImportOptions::default().with_controls_off_override(true),
    )
    .unwrap();
    assert!(sim.controls_off);
    assert!(sim.control_mode_override_recorded);
    assert!(
        diags
            .iter()
            .any(|d| d.code() == "READ.DSS.SIMULATION_CONTROL_OVERRIDDEN")
    );
}

#[test]
fn file_and_inline_profiles_evaluate_identically_and_share_storage() {
    let csv_pq = "0.0, 10.0, 4.0\n0.5, 20.0, 8.0\n1.0, 30.0, 12.0\n";
    let sng_pairs: Vec<u8> = [(0.0_f32, 0.25_f32), (0.5, 0.75), (1.0, 1.25)]
        .into_iter()
        .flat_map(|(h, m)| [h.to_le_bytes(), m.to_le_bytes()].concat())
        .collect();

    let deck = "\
new circuit.c basekv=0.4156921938 pu=1.0 phases=3 bus1=src.1.2.3
new loadshape.inline_pq npts=3 interval=0 hour=[0.0 0.5 1.0] mult=[10.0 20.0 30.0] qmult=[4.0 8.0 12.0] useactual=yes
new loadshape.file_pq npts=3 interval=0 pqcsvfile=pq.csv useactual=yes
new loadshape.sng_irr npts=3 interval=0 sngfile=irreg.sng
new load.la phases=1 bus1=src.1 kv=0.24 kw=1 kvar=0 model=1 daily=inline_pq
new load.lb phases=1 bus1=src.2 kv=0.24 kw=1 kvar=0 model=1 daily=file_pq
new load.lc phases=1 bus1=src.3 kv=0.24 kw=100 kvar=40 model=2 daily=sng_irr
new load.ld like=lc bus1=src.1
set mode=daily controlmode=off stepsize=15m number=4
solve
";
    let src = Source::from_memory("files.dss", deck.as_bytes())
        .unwrap()
        .with_named_buffer("pq.csv", csv_pq.as_bytes().to_vec())
        .unwrap()
        .with_named_buffer("irreg.sng", sng_pairs)
        .unwrap();

    let (sim, _) = extract_dss_simulation(&src, &DssSimulationImportOptions::default()).unwrap();
    // 3 distinct shapes (`inline_pq`, `file_pq`, `sng_irr`) even though 4 loads reference them!
    assert_eq!(sim.load_profiles.len(), 3);

    let by_name = |name: &str| sim.load_profiles.iter().find(|p| p.name() == name).unwrap();
    let p_inline = by_name("inline_pq");
    let p_file = by_name("file_pq");
    let p_sng = by_name("sng_irr");
    assert_eq!(
        p_inline.meaning(),
        DistProfileMeaning::ActualKilowattsKilovars
    );
    assert_eq!(p_sng.precision(), DistProfilePrecision::Float32);

    for mins in [0_u64, 15, 30, 45, 60, 75] {
        let t = SimulationInstant::from_parts(mins * 60, 0).unwrap();
        assert_eq!(p_inline.evaluate(t), p_file.evaluate(t));
    }
    let sng_t = SimulationInstant::from_parts(15 * 60, 0).unwrap();
    assert!((p_sng.evaluate(sng_t).p - 0.5).abs() < 1e-6);
}

#[test]
fn unsupported_sequences_and_missing_references_report_locations() {
    for (bad_tail, expected_substr) in [
        (
            "set mode=daily controlmode=off\nsolve\nedit load.l1 kw=99\n",
            "after `Solve`",
        ),
        (
            "set mode=snapshot controlmode=off\nsolve\nset mode=daily controlmode=off\nsolve\n",
            "multi-stage Solve",
        ),
        (
            "set mode=daily controlmode=off\nsolve\nsolve\n",
            "multiple `Solve`",
        ),
        (
            "set mode=daily controlmode=off\nallocateloads\nsolve\n",
            "executive command `allocateloads`",
        ),
        (
            "edit load.l1 daily=missing_shape\nset mode=daily controlmode=off\nsolve\n",
            "missing LoadShape `missing_shape`",
        ),
        (
            "edit load.l1 daily=none\nset mode=daily controlmode=off\nsolve\n",
            "missing LoadShape `none`",
        ),
        (
            // Only `Clear` resets the Solve history; a second circuit after
            // a Solve is a post-Solve mutation, and two circuits never import.
            "set mode=daily controlmode=off\nsolve\n\
             new circuit.b basekv=0.4156921938 pu=1.0 phases=3 bus1=src2.1.2.3\n\
             set mode=daily controlmode=off\nsolve\n",
            "second `New Circuit` without `Clear`",
        ),
        (
            "new circuit.b basekv=0.4156921938 pu=1.0 phases=3 bus1=src2.1.2.3\n\
             set mode=daily controlmode=off\nsolve\n",
            "second `New Circuit` without `Clear`",
        ),
        (
            "edit load.l1 xfkva=100 allocationfactor=0.5\nset mode=daily controlmode=off\nsolve\n",
            "SIM_READINESS.LOAD.NOMINAL_POWER_UNSUPPORTED",
        ),
        (
            "edit load.l1 kwh=7200 kwhdays=30\nset mode=daily controlmode=off\nsolve\n",
            "SIM_READINESS.LOAD.NOMINAL_POWER_UNSUPPORTED",
        ),
        (
            // Set allocationfactors/cfactors restate every load's nominal power.
            "set allocationfactors=0.5\nset mode=daily controlmode=off\nsolve\n",
            "`Set allocationfactors=0.5` changes every load's nominal power",
        ),
        (
            "set cfactors=4\nset mode=daily controlmode=off\nsolve\n",
            "`Set cfactors=4` changes every load's nominal power",
        ),
        (
            // Only Line, Load, and Vsource enable state is materialized.
            "new capacitor.c1 bus1=src phases=3 kvar=100 kv=0.4156921938\n\
             disable capacitor.c1\nset mode=daily controlmode=off\nsolve\n",
            "`disable capacitor.c1` is outside the restricted sequential simulation subset",
        ),
        (
            "new transformer.t1 phases=3 windings=2 buses=[src.1.2.3 lv.1.2.3.0] conns=[wye wye] \
             kvs=[0.4156921938 0.4156921938] kvas=[500 500] xhl=4\n\
             new regcontrol.r1 transformer=t1 winding=2 vreg=120 ptratio=2 tapnum=4\n\
             set mode=daily controlmode=off\nsolve\n",
            "SIM_READINESS.CONTROL.TAP_ASSIGNMENT_UNSUPPORTED",
        ),
        (
            "new load.ln phases=1 bus1=src.1.5 kv=0.24 kw=5 kvar=1 model=1 rneut=10 xneut=0\n\
             set mode=daily controlmode=off\nsolve\n",
            "SIM_READINESS.LOAD.NEUTRAL_IMPEDANCE_UNSUPPORTED",
        ),
    ] {
        let deck = format!(
            "new circuit.c basekv=0.4156921938 pu=1.0 phases=3 bus1=src.1.2.3\n\
             new load.l1 phases=1 bus1=src.1 kv=0.24 kw=50 kvar=20 model=1\n\
             {bad_tail}"
        );
        let src = Source::from_memory("bad.dss", deck.as_bytes()).unwrap();
        let err = extract_dss_simulation(&src, &DssSimulationImportOptions::default()).unwrap_err();
        assert!(
            err.to_string().contains(expected_substr),
            "expected `{expected_substr}` in `{err}`"
        );
    }
}

#[test]
fn inactive_regcontrol_and_capcontrol_project_reversibly() {
    let deck = "\
new circuit.c basekv=12.47 pu=1.0 phases=3 bus1=src.1.2.3 r1=0.05 x1=0.20 r0=0.10 x0=0.40
new transformer.t1 phases=3 windings=2 buses=[src.1.2.3 b2.1.2.3.0] conns=[delta wye] kvs=[12.47 0.4156921938] kvas=[500 500] taps=[1.0 1.0125] xhl=4
new regcontrol.r1 transformer=t1 winding=2 vreg=122 band=2 ptratio=2
new capacitor.cap1 phases=3 bus1=b2.1.2.3 kvar=150 kv=0.4156921938
new capcontrol.cc1 element=transformer.t1 terminal=2 capacitor=cap1 type=voltage
new load.l1 phases=3 conn=wye bus1=b2.1.2.3.0 kv=0.4156921938 kw=120 kvar=40 model=1
set mode=daily controlmode=off stepsize=1h number=24
solve
";
    let src = Source::from_memory("ctrl.dss", deck.as_bytes()).unwrap();
    let (sim, _) = extract_dss_simulation(&src, &DssSimulationImportOptions::default()).unwrap();
    assert_eq!(sim.capability_report.inactive_controls.len(), 2);

    let (proj, _) = project_fixed_state_network(
        &sim.network,
        true,
        LoadLawQualificationPolicy::QualifiedDssSubset,
    )
    .unwrap();
    assert_eq!(proj.network().untyped_objects().as_slice(), []);
    assert_eq!(proj.restore_network().untyped_objects().len(), 2);
}

#[test]
fn read_only_output_commands_warn_while_state_mutating_commands_reject() {
    let deck_with_outputs = "\
Clear
New Circuit.c basekv=12.47 pu=1.0 phases=3 bus1=src
New Line.l1 bus1=src.1.2.3 bus2=b1.1.2.3 phases=3 r1=0.02 x1=0.05 length=1 units=km
New Load.ld1 bus1=b1.1.2.3.0 phases=3 conn=wye kv=12.47 kw=30 kvar=12 vminpu=0.8 vmaxpu=1.2
Set mode=daily controlmode=off stepsize=1h number=4
Solve
Sample
Totals
Show Voltages LN Nodes
Export Currents
Plot Profile
";
    let src = Source::from_memory("outputs.dss", deck_with_outputs.as_bytes()).unwrap();
    let (sim, diags) =
        extract_dss_simulation(&src, &DssSimulationImportOptions::default()).unwrap();
    assert_eq!(sim.step_count, 4);
    let ignored_count = diags
        .iter()
        .filter(|d| d.code() == "READ.DSS.SIMULATION_COMMAND_IGNORED")
        .count();
    assert_eq!(
        ignored_count, 5,
        "expected 5 ignored read-only commands: {diags:?}"
    );

    for mutating_verb in ["AllocateLoads", "MakePosSeq", "Reduce", "_SolveNoControl"] {
        let bad_deck = format!(
            "Clear\n\
             New Circuit.c basekv=12.47 pu=1.0 phases=3 bus1=src\n\
             New Line.l1 bus1=src.1.2.3 bus2=b1.1.2.3 phases=3 r1=0.02 x1=0.05 length=1 units=km\n\
             New Load.ld1 bus1=b1.1.2.3.0 phases=3 conn=wye kv=12.47 kw=30 kvar=12 vminpu=0.8 vmaxpu=1.2\n\
             Set mode=daily controlmode=off stepsize=1h number=4\n\
             Solve\n\
             {mutating_verb}\n"
        );
        let bad_src = Source::from_memory("bad.dss", bad_deck.into_bytes()).unwrap();
        let err = extract_dss_simulation(&bad_src, &DssSimulationImportOptions::default())
            .expect_err("state-changing or extra solve command must fail");
        assert_eq!(
            err.diagnostics()[0].code(),
            "READ.DSS.SIMULATION_UNSUPPORTED",
            "verb={mutating_verb}"
        );
    }
}

#[test]
fn clear_resets_solve_history_and_the_circuit() {
    let deck = "\
new circuit.a basekv=0.4156921938 pu=1.0 phases=3 bus1=srca.1.2.3
new load.la phases=1 bus1=srca.1 kv=0.24 kw=50 kvar=20 model=1
set mode=daily controlmode=off
solve
clear
new circuit.b basekv=0.4156921938 pu=1.0 phases=3 bus1=srcb.1.2.3
new load.lb phases=1 bus1=srcb.1 kv=0.24 kw=30 kvar=10 model=1
set mode=daily controlmode=off number=2
solve
";
    let src = Source::from_memory("clear.dss", deck.as_bytes()).unwrap();
    let (sim, _) = extract_dss_simulation(&src, &DssSimulationImportOptions::default()).unwrap();
    assert_eq!(sim.step_count, 2);
    let loads: Vec<&str> = sim
        .network
        .loads()
        .iter()
        .map(|l| l.name.as_str())
        .collect();
    assert_eq!(loads, ["lb"]);
}

#[test]
fn rneut_on_a_grounded_neutral_qualifies() {
    let deck = "\
new circuit.c basekv=0.4156921938 pu=1.0 phases=3 bus1=src.1.2.3
new load.l1 phases=1 bus1=src.1 kv=0.24 kw=50 kvar=20 model=1 rneut=10 xneut=0
set mode=daily controlmode=off
solve
";
    let src = Source::from_memory("rneut.dss", deck.as_bytes()).unwrap();
    extract_dss_simulation(&src, &DssSimulationImportOptions::default()).unwrap();
}

#[test]
fn parse_budget_truncation_refuses_sequential_import() {
    // A load's `kw=` dropped at the property budget would run at the default
    // kW; the static reader warns, the sequential importer refuses.
    let mut deck =
        String::from("new circuit.c basekv=0.4156921938 pu=1.0 phases=3 bus1=src.1.2.3\n");
    for k in 0..8 {
        writeln!(
            deck,
            "new load.l{k} phases=1 bus1=src.1 kv=0.24 kw=50 kvar=20 model=1"
        )
        .unwrap();
    }
    let truncating = deck.clone() + "set mode=daily controlmode=off\nsolve\n";
    let src = Source::from_memory("budget.dss", truncating.as_bytes()).unwrap();
    let options = DssSimulationImportOptions::default()
        .with_read_limits(DssReadLimits::default().max_properties(30));
    let err = extract_dss_simulation(&src, &options).unwrap_err();
    assert!(
        err.diagnostics()
            .iter()
            .any(|d| d.code() == "READ.DSS.VALUE_CLAMPED"),
        "{err}"
    );

    // Repeated `Disable Load.*` wildcards are charged to the same budget.
    let wildcard =
        deck + &"disable load.*\n".repeat(64) + "set mode=daily controlmode=off\nsolve\n";
    let src = Source::from_memory("wildcard.dss", wildcard.as_bytes()).unwrap();
    let options = DssSimulationImportOptions::default()
        .with_read_limits(DssReadLimits::default().max_properties(200));
    let err = extract_dss_simulation(&src, &options).unwrap_err();
    assert!(
        err.diagnostics()
            .iter()
            .any(|d| d.code() == "READ.DSS.INCLUDE_BUDGET"),
        "{err}: {:?}",
        err.diagnostics()
    );
}

/// A 0.4 kV feeder with one line, one load, and `extra` script lines.
fn feeder(extra: &str) -> Source {
    let deck = format!(
        "new circuit.c basekv=0.4156921938 pu=1.0 phases=3 bus1=src.1.2.3\n\
         new line.l1 phases=3 bus1=src.1.2.3 bus2=b.1.2.3 r1=0.1 x1=0.1 r0=0.3 x0=0.3 c1=0 c0=0\n\
         new load.d1 phases=1 bus1=b.1 kv=0.24 kw=10 kvar=2 model=1\n\
         {extra}\nsolve\n"
    );
    Source::from_memory("feeder.dss", deck.into_bytes()).unwrap()
}

#[test]
fn recorders_are_retained_with_a_warning_and_never_projected_away() {
    let source = feeder(
        "new energymeter.em element=line.l1 1\n\
         new energymeter.em2 line.l1 2 action=clear\n\
         new monitor.m1 line.l1 1 mode=1 ppolar=no\n\
         new sensor.s1 element=line.l1 terminal=1 kvbase=0.4 currents=[9 9 9]\n\
         set mode=daily controlmode=off number=3",
    );
    let (sim, diagnostics) =
        extract_dss_simulation(&source, &DssSimulationImportOptions::default()).unwrap();
    let names = |network: &powerio_dist::MulticonductorNetwork| -> Vec<String> {
        network
            .untyped_objects()
            .iter()
            .map(|o| format!("{}.{}", o.class, o.name))
            .collect()
    };
    let recorders = [
        "energymeter.em",
        "energymeter.em2",
        "monitor.m1",
        "sensor.s1",
    ];
    assert_eq!(names(&sim.network), recorders);
    let retained: Vec<_> = sim
        .capability_report
        .warnings()
        .filter(|w| w.code == "SIM_READINESS.OBSERVATION.NATIVE_METER_RETAINED")
        .collect();
    assert_eq!(retained.len(), 4);
    assert!(retained.iter().all(|w| w.component.is_some()));
    for class in ["energymeter", "monitor", "sensor"] {
        assert!(
            diagnostics
                .iter()
                .any(|d| d.code() == "READ.DSS.RETAINED_SOURCE_ONLY"
                    && d.severity() == powerio_core::DiagnosticSeverity::Warning
                    && d.message().contains(&format!("`{class}`"))),
            "{class}: {diagnostics:?}"
        );
    }
    let (projection, _) = project_fixed_state_network(
        &sim.network,
        true,
        LoadLawQualificationPolicy::QualifiedDssSubset,
    )
    .unwrap();
    assert_eq!(names(projection.network()), recorders);
}

#[test]
fn meter_actions_that_change_the_circuit_are_refused() {
    for meter in [
        "new energymeter.em element=line.l1 action=allocate",
        "new energymeter.em element=line.l1 act=Reduce",
        "new energymeter.em line.l1 1 a",
        "new energymeter.em line.l1 1\nenergymeter.em.action=r",
        "new energymeter.em line.l1 1\nedit energymeter.em line.l1 1 reduce",
        "new energymeter.em line.l1 1 action=allocate\nenergymeter.em.action=clear",
        "new energymeter.em line.l1 1 action=unknown",
        "new energymeter.em line.l1 1 action=allocate enabled=no",
    ] {
        let source = feeder(&format!("{meter}\nset mode=daily controlmode=off"));
        let error =
            extract_dss_simulation(&source, &DssSimulationImportOptions::default()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("SIM_READINESS.OBSERVATION.METER_ACTION_UNSUPPORTED"),
            "{meter}: {error}"
        );
    }
}

#[test]
fn recorders_do_not_hide_other_blockers() {
    for (extra, expected) in [
        (
            "new load.d2 phases=1 bus1=b.2 kv=0.24 kw=1 model=5",
            "SIM_READINESS.LOAD.MODEL_UNQUALIFIED",
        ),
        (
            "new relay.r monitoredobj=line.l1 monitoredterm=1",
            "SIM_READINESS.OBJECT.UNSUPPORTED",
        ),
    ] {
        let source = feeder(&format!(
            "new monitor.m1 line.l1 1\n{extra}\nset mode=daily controlmode=off"
        ));
        let error =
            extract_dss_simulation(&source, &DssSimulationImportOptions::default()).unwrap_err();
        assert!(error.to_string().contains(expected), "{extra}: {error}");
    }
}

#[test]
fn any_control_mode_imports_without_an_active_controller() {
    for (mode, control) in [
        ("daily", ""),
        ("daily", "controlmode=static"),
        ("yearly", "controlmode=event"),
        ("dutycycle", ""),
        ("daily", "controlmode=time"),
    ] {
        let source = feeder(&format!("set mode={mode} {control} number=2"));
        let (sim, diagnostics) =
            extract_dss_simulation(&source, &DssSimulationImportOptions::default()).unwrap();
        assert!(sim.controls_off);
        assert!(!sim.control_mode_override_recorded);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.code() == "READ.DSS.SIMULATION_CONTROL_MODE_UNUSED"),
            "{mode} {control}: {diagnostics:?}"
        );
    }
}

#[test]
fn an_active_controller_still_needs_controls_off() {
    let transformer = "new transformer.t1 phases=3 windings=2 buses=[b.1.2.3 lv.1.2.3.0] conns=[wye wye] \
                       kvs=[0.4156921938 0.4156921938] kvas=[500 500] xhl=4";
    let regulator = format!("{transformer}\nnew regcontrol.r1 transformer=t1 winding=2 vreg=120");
    for (extra, name) in [
        (regulator.as_str(), "regcontrol.r1"),
        (
            "new capacitor.c1 bus1=b phases=3 kvar=9 kv=0.4156921938\n\
             new capcontrol.cc element=line.l1 capacitor=c1 type=voltage",
            "capcontrol.cc",
        ),
        (
            "new pvsystem.pv phases=1 bus1=b.1 kv=0.24 kva=5 pmpp=5\nnew invcontrol.ic mode=voltvar",
            "invcontrol.ic",
        ),
        ("new fuse.f monitoredobj=line.l1", "fuse.f"),
        ("new swtcontrol.sw switchedobj=line.l1", "swtcontrol.sw"),
    ] {
        let error = extract_dss_simulation(
            &feeder(&format!("{extra}\nset mode=daily")),
            &DssSimulationImportOptions::default(),
        )
        .unwrap_err();
        let message = error.to_string();
        assert!(
            message.contains("effective controlmode is `static`") && message.contains(name),
            "{message}"
        );
    }

    // OpenDSS never samples a disabled controller.
    let capacitor = "new capacitor.c1 bus1=b phases=3 kvar=9 kv=0.4156921938\n\
                     new capcontrol.cc element=line.l1 capacitor=c1 type=voltage";
    let read = |extra: &str| {
        extract_dss_simulation(
            &feeder(&format!("{extra}\nset mode=daily")),
            &DssSimulationImportOptions::default(),
        )
    };
    read(&format!("{regulator} enabled=no")).unwrap();
    read(&format!("{capacitor} enabled=no")).unwrap();
    // `like=` copies the settings but not the disabled state, and a later
    // command or edit decides.
    for (extra, name) in [
        (
            format!("{capacitor} enabled=no\nnew capcontrol.c2 like=cc"),
            "capcontrol.c2",
        ),
        (
            format!("{capacitor} enabled=no\nedit capcontrol.cc enabled=yes"),
            "capcontrol.cc",
        ),
        (
            format!("{capacitor} enabled=no\nenable capcontrol.cc"),
            "capcontrol.cc",
        ),
    ] {
        let error = read(&extra).unwrap_err().to_string();
        assert!(error.contains(name), "{extra}: {error}");
    }
}

#[test]
fn a_refused_include_names_the_option_that_widens_the_root() {
    let root = tempfile::tempdir().unwrap();
    let case = root.path().join("case");
    std::fs::create_dir(&case).unwrap();
    std::fs::write(
        root.path().join("loads.dss"),
        "new load.d1 phases=1 bus1=src.1 kv=0.24 kw=10 kvar=2 model=1\n",
    )
    .unwrap();
    let master = case.join("Master.dss");
    std::fs::write(
        &master,
        "new circuit.c basekv=0.4156921938 pu=1.0 phases=3 bus1=src.1.2.3\n\
         redirect ../loads.dss\nset mode=daily number=2\nsolve\n",
    )
    .unwrap();
    let options = DssSimulationImportOptions::default();
    let message = extract_dss_simulation(&Source::open(&master).unwrap(), &options)
        .unwrap_err()
        .to_string();
    assert!(message.contains("READ.DSS.INCLUDE_REFUSED"), "{message}");
    assert!(message.contains("with_acquisition_root"), "{message}");
    // A source in memory has no root to widen, so the advice names both ways.
    assert!(message.contains("merge them into the case"), "{message}");

    let widened = Source::open(&master)
        .unwrap()
        .with_acquisition_root(root.path())
        .unwrap();
    let (sim, _) = extract_dss_simulation(&widened, &options).unwrap();
    assert_eq!(sim.bindings.len(), 1);
}

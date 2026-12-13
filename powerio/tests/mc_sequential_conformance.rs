//! End-to-end J01 OpenDSS conformance and PowerIO IR portability tests for
//! `McSequentialSimulation` (`PIO07`, `PIO08`, Gates `A01`–`A06` and `A11`).
//!
//! Reference oracle: `OpenDSSDirect.py 0.9.4` (`DSS-Python 0.15.7`,
//! `DSS C-API 0.14.5 rev 87d85c2622c8281b92255335bc7c09b11191b21d`).

use powerio::{
    Destination, DssSimulationImportOptions, EmittedOutput, FormatId, LoadLawQualificationPolicy,
    McSequentialSimulation, PioValue, Source, deserialize, emit, import_dss_sequential_simulation,
    import_dss_sequential_simulation_with_options, parse, serialize,
};

const J01_BASE_CIRCUIT: &str = "\
Clear
New Circuit.j01ref basekv=12.47 pu=1.0 phases=3 bus1=src r1=0.000001 x1=0.000001 r0=0.000001 x0=0.000001
New Line.l1 bus1=src.1.2.3 bus2=b1.1.2.3 phases=3 r1=0.000001 x1=0.000001 r0=0.000001 x0=0.000001 length=0.001 units=km
New LoadShape.s_fixed npts=4 interval=1 mult=(0.6 0.9 1.2 0.75) qmult=(0.5 0.8 1.1 0.7)
New LoadShape.s_interp npts=3 interval=0 hour=(0.5 1.5 3.0) mult=(0.4 1.0 0.7) qmult=(0.2 0.8 0.5)
New LoadShape.s_duty npts=3 sinterval=10 mult=(1.1 0.8 1.3)
New LoadShape.s_act_pf npts=4 interval=1 mult=(12.0 18.0 24.0 15.0) useactual=yes
New LoadShape.s_act_kvar npts=4 interval=1 mult=(12.0 18.0 24.0 15.0) useactual=yes
New GrowthShape.g1 npts=2 year=(1 2) mult=(1.05 1.10)
New Load.wye3 bus1=b1.1.2.3.0 phases=3 conn=wye kv=12.47 kw=30 kvar=12 vminpu=0.8 vmaxpu=1.2 daily=s_fixed duty=s_duty growth=g1
New Load.delta3 bus1=b1.1.2.3 phases=3 conn=delta kv=12.47 kw=45 kvar=18 vminpu=0.8 vmaxpu=1.2 status=exempt daily=s_interp
New Load.fixed1 bus1=b1.1.0 phases=1 conn=wye kv=7.2 kw=9 kvar=3 vminpu=0.8 vmaxpu=1.2 status=fixed daily=s_fixed
New Load.act_pf bus1=b1.2.0 phases=1 conn=wye kv=7.2 kw=10 pf=0.8 vminpu=0.8 vmaxpu=1.2 daily=s_act_pf
New Load.act_kvar bus1=b1.3.0 phases=1 conn=wye kv=7.2 kw=10 kvar=4 vminpu=0.8 vmaxpu=1.2 daily=s_act_kvar
Set voltagebases=(12.47)
CalcVoltageBases
";

struct ExpectedStep<'a> {
    next_clock_s: f64,
    loads_w_var: &'a [(&'a str, f64, f64)],
}

fn assert_j01_case(name: &str, set_cmd: &str, expected_steps: &[ExpectedStep<'_>]) {
    let script = format!("{J01_BASE_CIRCUIT}{set_cmd}\nSolve\n");
    let source = Source::from_memory("j01.dss", script.into_bytes())
        .unwrap()
        .with_format(FormatId::new("dss").unwrap());
    let sim = import_dss_sequential_simulation(source)
        .unwrap_or_else(|e| panic!("{name} failed to import: {e}"))
        .into_value();
    assert_eq!(sim.settings().step_count as usize, expected_steps.len());

    for (idx, exp) in expected_steps.iter().enumerate() {
        let sched = sim.step_schedule(idx as u64).unwrap();
        assert!(
            (sched.next_clock.as_seconds_f64() - exp.next_clock_s).abs() < 1e-9,
            "{name} step {idx} next_clock: got {}, expected {}",
            sched.next_clock.as_seconds_f64(),
            exp.next_clock_s
        );
        let branch_powers = sim.evaluate_loads_at(sched.sample_time).unwrap();
        for &(load_name, exp_p_w, exp_q_var) in exp.loads_w_var {
            let (sum_p, sum_q) = branch_powers
                .iter()
                .filter(|b| b.branch.load() == load_name)
                .fold((0.0_f64, 0.0_f64), |(acc_p, acc_q), b| {
                    (acc_p + b.p_w, acc_q + b.q_var)
                });
            assert!(
                (sum_p - exp_p_w).abs() < 1e-3,
                "{name} step {idx} load {load_name} P: got {sum_p}, expected {exp_p_w}"
            );
            assert!(
                (sum_q - exp_q_var).abs() < 1e-3,
                "{name} step {idx} load {load_name} Q: got {sum_q}, expected {exp_q_var}"
            );
        }
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn j01_oracle_matches_all_sequential_modes_ties_to_even_and_option_ordering() {
    // 1. Daily mode with nonzero t0=1800s (0.5h): samples at 1.5h, 2.5h, 3.5h, 4.5h ->
    // exercises IEEE round-ties-to-even on fixed-interval midpoints (1.5->2, 2.5->2, 3.5->4, 4.5->4->wrap)!
    assert_j01_case(
        "daily_offset_t0",
        "Set mode=daily year=3 hour=0 sec=1800 stepsize=3600s number=4 loadmult=1.25 %growth=4.0 controlmode=off",
        &[
            ExpectedStep {
                next_clock_s: 5400.0,
                loads_w_var: &[
                    ("wye3", 38_981.25, 13_860.0),
                    ("delta3", 48_672.0, 15_575.04),
                    ("fixed1", 9_734.4, 3_244.8),
                    ("act_pf", 18_000.0, 13_500.0),
                    ("act_kvar", 18_000.0, 0.0),
                ],
            },
            ExpectedStep {
                next_clock_s: 9000.0,
                loads_w_var: &[
                    ("wye3", 38_981.25, 13_860.0),
                    ("delta3", 38_937.6, 11_681.28),
                    ("fixed1", 9_734.4, 3_244.8),
                    ("act_pf", 18_000.0, 13_500.0),
                    ("act_kvar", 18_000.0, 0.0),
                ],
            },
            ExpectedStep {
                next_clock_s: 12_600.0,
                loads_w_var: &[
                    ("wye3", 32_484.375, 12_127.5),
                    ("delta3", 19_468.8, 3_893.76),
                    ("fixed1", 9_734.4, 3_244.8),
                    ("act_pf", 15_000.0, 11_250.0),
                    ("act_kvar", 15_000.0, 0.0),
                ],
            },
            ExpectedStep {
                next_clock_s: 16_200.0,
                loads_w_var: &[
                    ("wye3", 32_484.375, 12_127.5),
                    ("delta3", 48_672.0, 15_575.04),
                    ("fixed1", 9_734.4, 3_244.8),
                    ("act_pf", 15_000.0, 11_250.0),
                    ("act_kvar", 15_000.0, 0.0),
                ],
            },
        ],
    );

    // 2. Setting `year=` after `hour=`/`sec=` resets clock to 0 in DSS C-API 0.14.5.
    assert_j01_case(
        "daily_year_resets_clock",
        "Set mode=daily hour=0 sec=1800 stepsize=3600s number=2 year=3 loadmult=1.25 %growth=4.0 controlmode=off",
        &[
            ExpectedStep {
                next_clock_s: 3600.0,
                loads_w_var: &[
                    ("wye3", 25_987.5, 8_662.5),
                    ("delta3", 34_070.4, 9_734.4),
                    ("fixed1", 9_734.4, 3_244.8),
                    ("act_pf", 12_000.0, 9_000.0),
                    ("act_kvar", 12_000.0, 0.0),
                ],
            },
            ExpectedStep {
                next_clock_s: 7200.0,
                loads_w_var: &[
                    ("wye3", 38_981.25, 13_860.0),
                    ("delta3", 43_804.8, 13_628.16),
                    ("fixed1", 9_734.4, 3_244.8),
                    ("act_pf", 18_000.0, 13_500.0),
                    ("act_kvar", 18_000.0, 0.0),
                ],
            },
        ],
    );

    // 3. Yearly mode: `daily=` populates `yearly=` when `yearly=` was unset, and `Exempt` still multiplies `LoadMult`.
    assert_j01_case(
        "yearly_run",
        "Set mode=yearly year=2 hour=0 sec=0 stepsize=1h number=3 loadmult=1.20 %growth=3.0 controlmode=off",
        &[
            ExpectedStep {
                next_clock_s: 3600.0,
                loads_w_var: &[
                    ("wye3", 22_680.0, 7_560.0),
                    ("delta3", 38_934.0, 11_124.0),
                    ("fixed1", 9_270.0, 3_090.0),
                    ("act_pf", 12_000.0, 9_000.0),
                    ("act_kvar", 12_000.0, 0.0),
                ],
            },
            ExpectedStep {
                next_clock_s: 7200.0,
                loads_w_var: &[
                    ("wye3", 34_020.0, 12_096.0),
                    ("delta3", 50_058.0, 15_573.6),
                    ("fixed1", 9_270.0, 3_090.0),
                    ("act_pf", 18_000.0, 13_500.0),
                    ("act_kvar", 18_000.0, 0.0),
                ],
            },
            ExpectedStep {
                next_clock_s: 10_800.0,
                loads_w_var: &[
                    ("wye3", 45_360.0, 16_632.0),
                    ("delta3", 38_934.0, 11_124.0),
                    ("fixed1", 9_270.0, 3_090.0),
                    ("act_pf", 24_000.0, 18_000.0),
                    ("act_kvar", 24_000.0, 0.0),
                ],
            },
        ],
    );

    // 4. Dutycycle mode: uses `duty=` when present and falls back to `daily=` when `duty=` is absent.
    assert_j01_case(
        "duty_run",
        "Set mode=dutycycle controlmode=off year=2 stepsize=5s number=4 loadmult=1.15 %growth=2.0",
        &[
            ExpectedStep {
                next_clock_s: 5.0,
                loads_w_var: &[
                    ("wye3", 47_092.5, 18_837.0),
                    ("delta3", 51.0, 10.2),
                    ("fixed1", 9_180.0, 3_060.0),
                    ("act_pf", 15_000.0, 11_250.0),
                    ("act_kvar", 15_000.0, 0.0),
                ],
            },
            ExpectedStep {
                next_clock_s: 10.0,
                loads_w_var: &[
                    ("wye3", 39_847.5, 15_939.0),
                    ("delta3", 102.0, 20.4),
                    ("fixed1", 9_180.0, 3_060.0),
                    ("act_pf", 15_000.0, 11_250.0),
                    ("act_kvar", 15_000.0, 0.0),
                ],
            },
            ExpectedStep {
                next_clock_s: 15.0,
                loads_w_var: &[
                    ("wye3", 28_980.0, 11_592.0),
                    ("delta3", 153.0, 30.6),
                    ("fixed1", 9_180.0, 3_060.0),
                    ("act_pf", 15_000.0, 11_250.0),
                    ("act_kvar", 15_000.0, 0.0),
                ],
            },
            ExpectedStep {
                next_clock_s: 20.0,
                loads_w_var: &[
                    ("wye3", 28_980.0, 11_592.0),
                    ("delta3", 204.0, 40.8),
                    ("fixed1", 9_180.0, 3_060.0),
                    ("act_pf", 15_000.0, 11_250.0),
                    ("act_kvar", 15_000.0, 0.0),
                ],
            },
        ],
    );

    // 5. Time mode with `loadshapeclass=duty` and `t0 = 5s`: samples at `5s, 15s, 25s`, advances clock to `15s, 25s, 35s`.
    assert_j01_case(
        "time_duty_offset_t0",
        "Set mode=time loadshapeclass=duty year=2 hour=0 sec=5 stepsize=10s number=3 loadmult=1.10 %growth=2.5 controlmode=off",
        &[
            ExpectedStep {
                next_clock_s: 15.0,
                loads_w_var: &[
                    ("wye3", 45_045.0, 18_018.0),
                    ("delta3", 51.25, 10.25),
                    ("fixed1", 9_225.0, 3_075.0),
                    ("act_pf", 15_000.0, 11_250.0),
                    ("act_kvar", 15_000.0, 0.0),
                ],
            },
            ExpectedStep {
                next_clock_s: 25.0,
                loads_w_var: &[
                    ("wye3", 27_720.0, 11_088.0),
                    ("delta3", 153.75, 30.75),
                    ("fixed1", 9_225.0, 3_075.0),
                    ("act_pf", 15_000.0, 11_250.0),
                    ("act_kvar", 15_000.0, 0.0),
                ],
            },
            ExpectedStep {
                next_clock_s: 35.0,
                loads_w_var: &[
                    ("wye3", 27_720.0, 11_088.0),
                    ("delta3", 256.25, 51.25),
                    ("fixed1", 9_225.0, 3_075.0),
                    ("act_pf", 15_000.0, 11_250.0),
                    ("act_kvar", 15_000.0, 0.0),
                ],
            },
        ],
    );

    // 6. Time mode with `loadshapeclass=none`: unshaped run uses static base kW/kvar (including UseActual peak capture).
    assert_j01_case(
        "time_none_offset_t0",
        "Set mode=time loadshapeclass=none year=2 hour=1 sec=0 stepsize=1800s number=2 loadmult=1.40 %growth=2.5 controlmode=off",
        &[
            ExpectedStep {
                next_clock_s: 5400.0,
                loads_w_var: &[
                    ("wye3", 44_100.0, 17_640.0),
                    ("delta3", 46_125.0, 18_450.0),
                    ("fixed1", 9_225.0, 3_075.0),
                    ("act_pf", 34_440.0, 25_830.0),
                    ("act_kvar", 34_440.0, 0.0),
                ],
            },
            ExpectedStep {
                next_clock_s: 7200.0,
                loads_w_var: &[
                    ("wye3", 44_100.0, 17_640.0),
                    ("delta3", 46_125.0, 18_450.0),
                    ("fixed1", 9_225.0, 3_075.0),
                    ("act_pf", 34_440.0, 25_830.0),
                    ("act_kvar", 34_440.0, 0.0),
                ],
            },
        ],
    );
}

#[test]
fn portable_ir_survives_deleting_all_dss_csv_and_binary_profile_files_and_static_parse_stays_guarded()
 {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();

    // External CSV, sngfile (f32), dblfile (f64), and Redirect sub-deck.
    std::fs::write(root.join("p_daily.csv"), "0.5\n1.0\n1.5\n").unwrap();
    let sng_bytes: Vec<u8> = [0.25_f32, 0.5_f32, 0.75_f32]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect();
    std::fs::write(root.join("q_daily.sng"), sng_bytes).unwrap();
    let dbl_bytes: Vec<u8> = [1.2_f64, 0.8_f64, 1.0_f64]
        .into_iter()
        .flat_map(f64::to_le_bytes)
        .collect();
    std::fs::write(root.join("p_duty.dbl"), dbl_bytes).unwrap();
    std::fs::write(
        root.join("shapes.dss"),
        "New LoadShape.csv_sng npts=3 interval=1 mult=(file=p_daily.csv) qmult=(sngfile=q_daily.sng)\n\
         New LoadShape.dbl_duty npts=3 sinterval=10 mult=(dblfile=p_duty.dbl)\n",
    )
    .unwrap();
    let main_path = root.join("master.dss");
    std::fs::write(
        &main_path,
        "Clear\n\
         New Circuit.porttest basekv=12.47 pu=1.0 phases=3 bus1=src\n\
         Redirect shapes.dss\n\
         New Line.l1 bus1=src.1.2.3 bus2=b1.1.2.3 phases=3 r1=0.02 x1=0.05 length=1 units=km\n\
         New Load.ld1 bus1=b1.1.2.3 phases=3 conn=wye kv=12.47 kw=30 kvar=12 vminpu=0.8 vmaxpu=1.2 daily=csv_sng duty=dbl_duty\n\
         Set mode=daily stepsize=1h number=3 controlmode=off\n\
         Solve\n",
    )
    .unwrap();

    // Gate A01: ordinary `powerio::parse` refuses non-snapshot OpenDSS solution modes.
    let static_err = parse(&main_path).expect_err("static parse must reject mode=daily");
    assert!(
        static_err
            .diagnostics()
            .iter()
            .any(|d| d.code() == "READ.DSS.SOURCE_UNRESOLVED"
                && d.message().contains("solution mode daily")),
        "unexpected static parse error: {static_err:?}"
    );

    // Explicit simulation import succeeds.
    let imported = import_dss_sequential_simulation(&main_path).expect("simulation imports");
    let before_steps: Vec<_> = (0..3)
        .map(|k| {
            let sched = imported.value().step_schedule(k).unwrap();
            let loads = imported
                .value()
                .evaluate_loads_at(sched.sample_time)
                .unwrap();
            (sched, loads)
        })
        .collect();

    // Serialize to PowerIO IR in memory, then DELETE the entire source directory!
    let ir_out = serialize(&imported, Destination::memory("sim.pio.json").unwrap()).unwrap();
    let EmittedOutput::Memory { artifacts } = ir_out.output() else {
        panic!("expected memory artifact");
    };
    let ir_bytes = artifacts[0].bytes().to_vec();
    drop(dir);
    assert!(!main_path.exists(), "source files must be deleted");

    // Deserialize without any external files and verify exact equivalence & byte stability.
    let restored_mod =
        deserialize(Source::from_memory("sim.pio.json", ir_bytes.clone()).unwrap()).unwrap();
    assert_eq!(
        restored_mod.value().type_name(),
        "powerio.McSequentialSimulation"
    );
    let reserialized =
        serialize(&restored_mod, Destination::memory("sim2.pio.json").unwrap()).unwrap();
    let EmittedOutput::Memory {
        artifacts: artifacts2,
    } = reserialized.output()
    else {
        panic!("expected memory artifact");
    };
    assert_eq!(artifacts2[0].bytes(), ir_bytes.as_slice());

    let PioValue::McSequentialSimulation(restored_sim) = restored_mod.value() else {
        panic!("expected McSequentialSimulation");
    };
    for (k, (exp_sched, exp_loads)) in before_steps.iter().enumerate() {
        let got_sched = restored_sim.step_schedule(k as u64).unwrap();
        let got_loads = restored_sim
            .evaluate_loads_at(got_sched.sample_time)
            .unwrap();
        assert_eq!(&got_sched, exp_sched);
        assert_eq!(&got_loads, exp_loads);
    }

    // Gate A04: emitting McSequentialSimulation to a static grid format emits its network with EMIT.CALCULATION.DATA_OMITTED.
    let emitted = emit(
        &restored_mod,
        "bmopf-json",
        Destination::memory("case.json").unwrap(),
    )
    .unwrap();
    assert!(
        emitted
            .diagnostics()
            .iter()
            .any(|d| d.code() == "EMIT.CALCULATION.DATA_OMITTED"),
        "expected EMIT.CALCULATION.DATA_OMITTED, got {:?}",
        emitted.diagnostics()
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn ieee13_controls_off_qualification_reports_unsupported_load_law_and_retains_inactive_controls() {
    let ieee13_dir = std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/data/dist/opendss/ieee13"
    ));
    let dir = tempfile::tempdir().expect("tempdir");
    for entry in std::fs::read_dir(ieee13_dir).unwrap() {
        let entry = entry.unwrap();
        if entry.path().is_file() {
            std::fs::copy(entry.path(), dir.path().join(entry.file_name())).unwrap();
        }
    }

    // 1. Wrapping unmodified IEEE13Nodeckt.dss (which contains a preliminary snapshot `Solve`)
    // is rejected explicitly rather than silently discarding the setup solve.
    let multi_solve_path = dir.path().join("multi_solve.dss");
    std::fs::write(
        &multi_solve_path,
        "Redirect IEEE13Nodeckt.dss\n\
         Set mode=daily stepsize=1h number=2 controlmode=off\n\
         Solve\n",
    )
    .unwrap();
    let err_setup = import_dss_sequential_simulation(&multi_solve_path)
        .expect_err("multi-Solve setup script must be rejected");
    assert_eq!(
        err_setup.diagnostics()[0].code(),
        "READ.DSS.SIMULATION_UNSUPPORTED"
    );

    // 2. Replace the preliminary snapshot Solve with EPRI's fixed-tap declarations.
    let base_text = std::fs::read_to_string(dir.path().join("IEEE13Nodeckt.dss")).unwrap();
    let fixed_tap_base = base_text.replace(
        "\nSolve\r\n",
        "\nTransformer.Reg1.Taps=[1.0 1.0625]\nTransformer.Reg2.Taps=[1.0 1.0500]\nTransformer.Reg3.Taps=[1.0 1.06875]\n",
    ).replace(
        "\nSolve\n",
        "\nTransformer.Reg1.Taps=[1.0 1.0625]\nTransformer.Reg2.Taps=[1.0 1.0500]\nTransformer.Reg3.Taps=[1.0 1.06875]\n",
    );
    std::fs::write(dir.path().join("IEEE13FixedTap.dss"), fixed_tap_base).unwrap();

    let run_path = dir.path().join("run_daily.dss");
    std::fs::write(
        &run_path,
        "Redirect IEEE13FixedTap.dss\n\
         Set mode=daily stepsize=1h number=2\n\
         Solve\n",
    )
    .unwrap();
    let source_no_off = Source::open(&run_path).unwrap();

    // Without controlmode=off or explicit override, IEEE-13 RegControls reject import.
    let err = import_dss_sequential_simulation(source_no_off.clone())
        .expect_err("active controlmode must fail without override");
    assert_eq!(
        err.diagnostics()[0].code(),
        "READ.DSS.SIMULATION_UNSUPPORTED"
    );

    // With override_controls_off under strict QualifiedDssSubset, IEEE-13's `model=5` load is reported!
    let err_law = import_dss_sequential_simulation_with_options(
        source_no_off.clone(),
        &DssSimulationImportOptions::default().with_controls_off_override(true),
    )
    .expect_err("IEEE-13 model=5 load must fail strict QualifiedDssSubset");
    assert_eq!(
        err_law.diagnostics()[0].code(),
        "BUILD.DIST.SIMULATION_CAPABILITY_BLOCKED"
    );
    assert!(
        err_law
            .diagnostics()
            .iter()
            .any(|d| d.code() == "READ.DSS.SIMULATION_CONTROL_OVERRIDDEN"),
        "capability failure must retain diagnostics gathered before qualification: {:?}",
        err_law.diagnostics()
    );
    assert!(
        err_law
            .to_string()
            .contains("SIM_READINESS.LOAD.MODEL_UNQUALIFIED"),
        "got {err_law}"
    );

    // Under NativeSolverLaws with explicit controls_off override, IEEE-13 qualifies and retains RegControls as inactive!
    let qualified: powerio::PioModule<McSequentialSimulation> =
        import_dss_sequential_simulation_with_options(
            source_no_off,
            &DssSimulationImportOptions::default()
                .with_controls_off_override(true)
                .with_load_law_policy(LoadLawQualificationPolicy::NativeSolverLaws),
        )
        .expect("IEEE-13 qualifies under NativeSolverLaws with controls_off override");

    assert!(qualified.value().settings().controls_off);
    assert!(qualified.value().settings().control_mode_override_recorded);
    assert!(
        qualified
            .diagnostics()
            .iter()
            .any(|d| d.code() == "READ.DSS.SIMULATION_CONTROL_OVERRIDDEN")
    );
    assert!(
        !qualified
            .value()
            .capability_report()
            .inactive_controls
            .is_empty(),
        "IEEE-13 RegControls must be retained as inactive control provenance"
    );
    assert!(
        !qualified
            .value()
            .capability_report()
            .source_equivalents
            .is_empty(),
        "IEEE-13 Vsource decomposition must be recorded"
    );
}

#[test]
fn j01_useactual_zero_q_and_read_only_commands_match_opendss_capi_0145() {
    // Pinned against `DSS C-API 0.14.5`:
    // In `Load.SetNominalLoad`, `ShapeFactor.im <> 0` governs UseActual Q:
    // a `0.0` Q sample (discrete or interpolated) derives kvar from PF when
    // `PFSpecified` is true (`pf=0.9` or `pf=-0.9`), and yields `0.0` when
    // `kvar=` was specified or when default PF was left unstated.
    let deck = "\
Clear
New Circuit.zeroq basekv=12.47 pu=1.0 phases=3 bus1=src r1=0.000001 x1=0.000001 r0=0.000001 x0=0.000001
New Line.l1 bus1=src.1.2.3 bus2=b1.1.2.3 phases=3 r1=0.000001 x1=0.000001 r0=0.000001 x0=0.000001 length=0.001 units=km
New LoadShape.s_pos npts=3 interval=1 mult=(10.0 10.0 0.0) qmult=(0.0 5.0 0.0) useactual=yes
New LoadShape.s_neg npts=3 interval=1 mult=(10.0 10.0 0.0) qmult=(0.0 -5.0 0.0) useactual=yes
New LoadShape.s_cross npts=3 interval=0 hour=(1 2 3) mult=(10.0 10.0 10.0) qmult=(-2.0 0.0 2.0) useactual=yes
New Load.ld_pf_pos bus1=b1.1.0 phases=1 conn=wye kv=7.2 kw=10 pf=0.9 vminpu=0.8 vmaxpu=1.2 daily=s_pos
New Load.ld_pf_neg bus1=b1.2.0 phases=1 conn=wye kv=7.2 kw=10 pf=-0.9 vminpu=0.8 vmaxpu=1.2 daily=s_neg
New Load.ld_kvar bus1=b1.3.0 phases=1 conn=wye kv=7.2 kw=10 kvar=4 vminpu=0.8 vmaxpu=1.2 daily=s_pos
New Load.ld_def_pf bus1=b1.1.0 phases=1 conn=wye kv=7.2 kw=10 vminpu=0.8 vmaxpu=1.2 daily=s_pos
New Load.ld_cross bus1=b1.2.0 phases=1 conn=wye kv=7.2 kw=10 pf=0.9 vminpu=0.8 vmaxpu=1.2 daily=s_cross
Set voltagebases=(12.47)
CalcVoltageBases
Set mode=daily stepsize=1h number=3 controlmode=off
Solve
Show Voltages LN Nodes
Totals
Sample
";
    let source = Source::from_memory("zeroq.dss", deck.as_bytes())
        .unwrap()
        .with_format(FormatId::new("dss").unwrap());
    let module = import_dss_sequential_simulation(source).unwrap();
    let ignored_warnings = module
        .diagnostics()
        .iter()
        .filter(|d| d.code() == "READ.DSS.SIMULATION_COMMAND_IGNORED")
        .count();
    assert_eq!(ignored_warnings, 3);

    let sim = module.into_value();
    let q_from_pf09 = 10_000.0 * (1.0 / (0.9_f64 * 0.9_f64) - 1.0).sqrt(); // 4_843.221_048... var

    let expected_steps: &[&[(&str, f64, f64)]] = &[
        // Step 0 (`hr = 1.0`): qmult = 0.0 on s_pos/s_neg, -2.0 on s_cross
        &[
            ("ld_pf_pos", 10_000.0, q_from_pf09),
            ("ld_pf_neg", 10_000.0, -q_from_pf09),
            ("ld_kvar", 10_000.0, 0.0),
            ("ld_def_pf", 10_000.0, 0.0),
            ("ld_cross", 10_000.0, -2_000.0),
        ],
        // Step 1 (`hr = 2.0`): qmult = +/-5.0 on s_pos/s_neg, 0.0 on s_cross -> derives from PF!
        &[
            ("ld_pf_pos", 10_000.0, 5_000.0),
            ("ld_pf_neg", 10_000.0, -5_000.0),
            ("ld_kvar", 10_000.0, 5_000.0),
            ("ld_def_pf", 10_000.0, 5_000.0),
            ("ld_cross", 10_000.0, q_from_pf09),
        ],
        // Step 2 (`hr = 3.0`): mult = 0.0, qmult = 0.0 on s_pos/s_neg, +2.0 on s_cross
        &[
            ("ld_pf_pos", 0.0, 0.0),
            ("ld_pf_neg", 0.0, 0.0),
            ("ld_kvar", 0.0, 0.0),
            ("ld_def_pf", 0.0, 0.0),
            ("ld_cross", 10_000.0, 2_000.0),
        ],
    ];

    for (step_idx, expected_loads) in expected_steps.iter().enumerate() {
        let sched = sim.step_schedule(step_idx as u64).unwrap();
        let evaluated = sim.evaluate_loads_at(sched.sample_time).unwrap();
        for &(name, exp_p, exp_q) in *expected_loads {
            let entry = evaluated
                .iter()
                .find(|e| e.branch.load() == name)
                .unwrap_or_else(|| panic!("missing load {name}"));
            assert!(
                (entry.p_w - exp_p).abs() < 1e-6,
                "step {step_idx} {name} P: got {}, expected {exp_p}",
                entry.p_w
            );
            assert!(
                (entry.q_var - exp_q).abs() < 1e-6,
                "step {step_idx} {name} Q: got {}, expected {exp_q}",
                entry.q_var
            );
        }
    }
}

fn import_deck(name: &str, deck: &str) -> powerio::PioModule<McSequentialSimulation> {
    let source = Source::from_memory(name, deck.as_bytes())
        .unwrap()
        .with_format(FormatId::new("dss").unwrap());
    import_dss_sequential_simulation(source).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn assert_load_steps(sim: &McSequentialSimulation, expected_steps: &[&[(&str, f64, f64)]]) {
    assert_eq!(sim.settings().step_count as usize, expected_steps.len());
    for (step_idx, expected_loads) in expected_steps.iter().enumerate() {
        let sched = sim.step_schedule(step_idx as u64).unwrap();
        let evaluated = sim.evaluate_loads_at(sched.sample_time).unwrap();
        for &(name, exp_p, exp_q) in *expected_loads {
            let (p, q) = evaluated
                .iter()
                .filter(|b| b.branch.load() == name)
                .fold((0.0_f64, 0.0_f64), |(p, q), b| (p + b.p_w, q + b.q_var));
            assert!(
                (p - exp_p).abs() < 1e-6,
                "step {step_idx} {name} P: got {p}, expected {exp_p}"
            );
            assert!(
                (q - exp_q).abs() < 1e-6,
                "step {step_idx} {name} Q: got {q}, expected {exp_q}"
            );
        }
    }
}

const R2_BASE_CIRCUIT: &str = "\
Clear
var @n=2
New Circuit.r2 basekv=12.47 pu=1.0 phases=3 bus1=src r1=0.000001 x1=0.000001 r0=0.000001 x0=0.000001
New Line.l1 bus1=src.1.2.3 bus2=b1.1.2.3 phases=3 r1=0.000001 x1=0.000001 r0=0.000001 x0=0.000001 length=0.001 units=km
New LoadShape.s1 npts=4 interval=1 mult=(0.5 0.8 1.1 0.7)
New LoadShape.s2 npts=4 interval=1 mult=(1.2 1.5 0.9 0.6)
New LoadShape.s3 npts=4 interval=1 mult=(0.3 0.4 0.2 0.1)
New Load.twice bus1=b1.1.0 phases=1 conn=wye kv=7.2 kw=10 kvar=4 vminpu=0.8 vmaxpu=1.2 daily=s1
Edit Load.twice daily=s2
New Load.plain bus1=b1.2.0 phases=1 conn=wye kv=7.2 kw=12 kvar=5 vminpu=0.8 vmaxpu=1.2
New Load.copy bus1=b1.3.0 phases=1 conn=wye kv=7.2 kw=6 kvar=2 vminpu=0.8 vmaxpu=1.2 daily=s3 yearly=s3 status=fixed
Edit Load.copy like=plain
Set voltagebases=(12.47)
CalcVoltageBases
";

#[test]
fn j01_repeated_daily_like_defaults_and_scanner_vars_match_opendss_capi_0145() {
    // Pinned against `DSS C-API 0.14.5`:
    // - `daily=` seeds `YearlyShapeObj` only while it is nil, so after
    //   `daily=s1` and `Edit daily=s2` the Yearly shape stays `s1`.
    // - `Load.MakeLike` copies the source's shapes and status even when the
    //   source never set them: `copy` drops `s3` and `status=fixed`.
    // - `@var` RPN expressions in `Set` and inline `Solve` options resolve
    //   against the script's variable table (`number=(@n 1 +)` is 3).
    let module = import_deck(
        "r2_yearly.dss",
        &format!(
            "{R2_BASE_CIRCUIT}Set mode=yearly stepsize=1h number=(@n 1 +) %growth=0 controlmode=off\nSolve\n"
        ),
    );
    let sim = module.value();
    let binding = |name: &str| {
        sim.bindings()
            .iter()
            .find(|b| b.load == name)
            .unwrap_or_else(|| panic!("missing binding {name}"))
    };
    assert_eq!(binding("twice").daily_profile.as_deref(), Some("s2"));
    assert_eq!(binding("twice").yearly_profile.as_deref(), Some("s1"));
    let copy = binding("copy");
    assert_eq!(copy.daily_profile, None);
    assert_eq!(copy.yearly_profile, None);
    assert_eq!(copy.duty_profile, None);
    assert_eq!(copy.status, powerio::McLoadStatus::Variable);
    assert!(copy.enabled);

    assert_load_steps(
        sim,
        &[
            &[
                ("twice", 5_000.0, 2_000.0),
                ("plain", 12_000.0, 5_000.0),
                ("copy", 12_000.0, 5_000.0),
            ],
            &[
                ("twice", 8_000.0, 3_200.0),
                ("plain", 12_000.0, 5_000.0),
                ("copy", 12_000.0, 5_000.0),
            ],
            &[
                ("twice", 11_000.0, 4_400.0),
                ("plain", 12_000.0, 5_000.0),
                ("copy", 12_000.0, 5_000.0),
            ],
        ],
    );

    // Inline `Solve` options see the same variable table: `number=(@n 2 *)`.
    let module = import_deck(
        "r2_daily.dss",
        &format!(
            "{R2_BASE_CIRCUIT}Set mode=daily stepsize=1h controlmode=off\nSolve number=(@n 2 *)\n"
        ),
    );
    assert_load_steps(
        module.value(),
        &[
            &[("twice", 12_000.0, 4_800.0), ("copy", 12_000.0, 5_000.0)],
            &[("twice", 15_000.0, 6_000.0), ("copy", 12_000.0, 5_000.0)],
            &[("twice", 9_000.0, 3_600.0), ("copy", 12_000.0, 5_000.0)],
            &[("twice", 6_000.0, 2_400.0), ("copy", 12_000.0, 5_000.0)],
        ],
    );
}

#[test]
fn j01_load_nominal_power_spec_types_3_and_4_are_refused() {
    // Pinned against `DSS C-API 0.14.5`: these loads do not run at the
    // default 10 kW. `xfkva=100 allocationfactor=0.5 pf=0.8` runs at
    // 44 kW / 33 kvar, `kwh=7200 kwhdays=30 cfactor=4 pf=0.8` at
    // 40 kW / 30 kvar, and `cfactor=4 pf=0.8` alone at 0 kW. The
    // sequential subset does not evaluate spec types 3 and 4, so it refuses
    // them rather than import the default kW.
    for props in [
        "xfkva=100 allocationfactor=0.5 pf=0.8",
        "allocationfactor=0.5 pf=0.8",
        "kwh=7200 kwhdays=30 cfactor=4 pf=0.8",
        "cfactor=4 pf=0.8",
    ] {
        let deck = format!(
            "Clear\n\
             New Circuit.c basekv=12.47 pu=1.0 phases=3 bus1=src\n\
             New Load.ld bus1=src.1 phases=1 conn=wye kv=7.2 {props} vminpu=0.8 vmaxpu=1.2\n\
             Set mode=daily stepsize=1h number=1 controlmode=off\nSolve\n"
        );
        let source = Source::from_memory("spec.dss", deck.into_bytes())
            .unwrap()
            .with_format(FormatId::new("dss").unwrap());
        let err = import_dss_sequential_simulation(source).unwrap_err();
        assert!(
            err.to_string()
                .contains("SIM_READINESS.LOAD.NOMINAL_POWER_UNSUPPORTED"),
            "{props}: {err}"
        );
    }
}

#[test]
fn dss_emission_of_a_simulation_projects_the_network_for_any_file_layout() {
    // A one-buffer deck carries a declared `dss` source; emission still
    // writes the network-only projection rather than echo the script.
    let module = import_deck(
        "one_file.dss",
        &format!("{J01_BASE_CIRCUIT}Set mode=yearly stepsize=1h number=2 controlmode=off\nSolve\n"),
    );
    let emitted = emit(&module, "dss", Destination::memory("out.dss").unwrap()).unwrap();
    assert!(
        emitted
            .diagnostics()
            .iter()
            .any(|d| d.code() == "EMIT.CALCULATION.DATA_OMITTED"),
        "{:?}",
        emitted.diagnostics()
    );
    let EmittedOutput::Memory { artifacts } = emitted.output() else {
        panic!("expected memory artifact");
    };
    let text = std::str::from_utf8(artifacts[0].bytes()).unwrap();
    let lower = text.to_ascii_lowercase();
    for absent in [
        "loadshape",
        "growthshape",
        "growth=",
        "daily=",
        "yearly=",
        "duty=",
    ] {
        assert!(
            !lower.contains(absent),
            "`{absent}` in emitted deck:\n{text}"
        );
    }
    assert!(lower.contains("new load.wye3"), "{text}");
    assert!(lower.contains("set mode=snapshot"), "{text}");
}

#[test]
fn serialize_refuses_simulation_identifiers_deserialize_would_reject() {
    let module = import_deck(
        "ident.dss",
        &format!("{J01_BASE_CIRCUIT}Set mode=daily stepsize=1h number=1 controlmode=off\nSolve\n"),
    );
    let sim = module.value();
    let long = McSequentialSimulation::new(
        sim.network().clone(),
        sim.load_profiles().to_vec(),
        sim.growth_profiles().to_vec(),
        sim.bindings().to_vec(),
        sim.settings()
            .clone()
            .with_compatibility_engine("x".repeat(65_537)),
        sim.observations().to_vec(),
    )
    .unwrap();
    let err = serialize(
        &powerio::PioModule::new(long),
        Destination::memory("sim.pio.json").unwrap(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("compatibility engine"), "{err}");
}

#[test]
fn j01_growth_default_and_enabled_one_match_opendss_capi_0145() {
    // Pinned against `DSS C-API 0.14.5`:
    // - `growth=default` binds the built-in `GrowthShape.default`
    //   (`year=(1 20) mult=(1.025 1.025)`), not the circuit `%growth`: with
    //   `%growth=0` at year 3 a 10 kW load runs at 10.50625 kW.
    // - A script that redefines `GrowthShape.default` uses its own curve.
    // - `enabled=1` disables a load: only a leading `y` or `t` enables it.
    let deck = |extra: &str, year: u32| {
        format!(
            "Clear\n\
             New Circuit.g basekv=12.47 pu=1.0 phases=3 bus1=src r1=0.000001 x1=0.000001 r0=0.000001 x0=0.000001\n\
             {extra}\
             New Load.gd bus1=src.1.0 phases=1 conn=wye kv=7.2 kw=10 kvar=0 vminpu=0.8 vmaxpu=1.2 growth=default\n\
             New Load.plain bus1=src.2.0 phases=1 conn=wye kv=7.2 kw=10 kvar=0 vminpu=0.8 vmaxpu=1.2\n\
             New Load.one bus1=src.3.0 phases=1 conn=wye kv=7.2 kw=10 kvar=0 vminpu=0.8 vmaxpu=1.2 enabled=no\n\
             Edit Load.one enabled=1\n\
             Set voltagebases=(12.47)\nCalcVoltageBases\n\
             Set mode=yearly year={year} number=1 stepsize=1h %growth=0 controlmode=off\nSolve\n"
        )
    };
    let module = import_deck("growth_builtin.dss", &deck("", 3));
    let sim = module.value();
    assert!(
        !sim.bindings()
            .iter()
            .find(|b| b.load == "one")
            .unwrap()
            .enabled
    );
    assert_load_steps(
        sim,
        &[&[
            ("gd", 10_506.25, 0.0),
            ("plain", 10_000.0, 0.0),
            ("one", 0.0, 0.0),
        ]],
    );

    let module = import_deck(
        "growth_redefined.dss",
        &deck(
            "New GrowthShape.default npts=2 year=(1 2) mult=(1.05 1.10)\n",
            2,
        ),
    );
    assert_load_steps(
        module.value(),
        &[&[("gd", 10_500.0, 0.0), ("plain", 10_000.0, 0.0)]],
    );
}

#[test]
fn sampled_snapshot_drops_the_stale_power_factor() {
    // P and Q multipliers of 1 and 0.5 on a 10 kW, pf=0.8 load give 3.75 kvar;
    // the projected network must carry that, not the source pf.
    let module = import_deck(
        "pf.dss",
        "Clear\n\
         New Circuit.p basekv=12.47 pu=1.0 phases=3 bus1=src r1=0.000001 x1=0.000001 r0=0.000001 x0=0.000001\n\
         New LoadShape.s npts=1 interval=1 mult=(1.0) qmult=(0.5)\n\
         New Load.ld bus1=src.1.0 phases=1 conn=wye kv=7.2 kw=10 pf=0.8 vminpu=0.8 vmaxpu=1.2 daily=s\n\
         Set voltagebases=(12.47)\nCalcVoltageBases\n\
         Set mode=daily number=1 stepsize=1h controlmode=off\nSolve\n",
    );
    let sim = module.value();
    let sample = sim.step_schedule(0).unwrap().sample_time;
    let (instance, _) = sim.to_mc_ac_pf_at(sample).unwrap();
    let load = instance
        .network()
        .loads()
        .iter()
        .find(|l| l.name == "ld")
        .unwrap();
    assert!(!load.extras.contains_key("pf"), "{:?}", load.extras);
    let q: f64 = load.q_nom.iter().sum();
    assert!((q - 3_750.0).abs() < 1e-6, "{q}");
}

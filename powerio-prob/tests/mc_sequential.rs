//! Integration tests for `McSequentialSimulation` and unambiguous operating-point
//! load-branch extraction (`PIO01`, `PIO04`, `PIO05`).

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use powerio_core::{FormatId, SimulationDuration, SimulationInstant, Source};
use powerio_dist::{
    DistLoadProfile, DistProfileMeaning, DistProfilePrecision, DistProfileSchedule,
    DistSamplingPolicy, DssSimulationImportOptions, LoadBranchId, LoadLawQualificationPolicy,
};
use powerio_prob::{
    McLoadReactiveSpec, McLoadSimulationBinding, McLoadStatus, McObservationRequest,
    McSequentialSimulation, McShapeClass, McSimulationMode, McSimulationSettings,
    MulticonductorOperatingPointBuilder,
};

struct CountingAllocator;

static ALLOCS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static MEASURING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn count_this_thread() {
    let _ = MEASURING.try_with(|flag| flag.set(true));
}

fn stop_counting_this_thread() {
    let _ = MEASURING.try_with(|flag| flag.set(false));
}

fn measuring() -> bool {
    MEASURING.try_with(std::cell::Cell::get).unwrap_or(false)
}

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if measuring() {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if measuring() {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static COUNTING: CountingAllocator = CountingAllocator;

fn dss_source(script: &str) -> Source {
    Source::from_memory("sim.dss", script.as_bytes().to_vec())
        .expect("memory source")
        .with_format(FormatId::new("dss").expect("dss format"))
}

fn parse_static_dss(script: &str) -> powerio_dist::MulticonductorNetwork {
    powerio_dist::parse(dss_source(script))
        .expect("static dss parse")
        .into_value()
}

fn error_code(err: &powerio_core::Error) -> &str {
    err.diagnostics()[0].code()
}

#[test]
#[allow(clippy::too_many_lines)]
fn operating_point_extracts_grounded_wye_branch_powers_and_rejects_ambiguous_topologies() {
    // Grounded wye (implicit ground + explicit grounded return 0 with zero return power) succeeds.
    let mut wye_net = parse_static_dss(
        "Clear\n\
         New Circuit.c basekv=12.47 pu=1.0 phases=3 bus1=src\n\
         New Line.l1 bus1=src.1.2.3 bus2=ldbus.1.2.3.0 phases=3 r1=0.05 x1=0.1 length=1 units=km\n\
         New Load.wye3 bus1=ldbus.1.2.3.0 phases=3 conn=wye kv=12.47 kw=30 kvar=15\n",
    );
    wye_net.loads_mut().push(powerio_dist::DistLoad::new(
        "wye_imp",
        "src",
        vec!["1".into(), "2".into(), "3".into()],
        powerio_dist::Configuration::Wye,
        vec![6_000.0, 6_000.0, 6_000.0],
        vec![2_000.0, 2_000.0, 2_000.0],
    ));
    // terminal_map on wye3 has [1, 2, 3, 4] (grounded neutral from .0), on wye_imp has [1, 2, 3] (implicit ground).
    let pt = MulticonductorOperatingPointBuilder::for_point(wye_net.clone())
        .load_active_powers(vec![
            10_000.0, 11_000.0, 12_000.0, 0.0, 6_000.0, 6_000.0, 6_000.0,
        ])
        .load_reactive_powers(vec![
            5_000.0, 5_500.0, 6_000.0, 0.0, 2_000.0, 2_000.0, 2_000.0,
        ])
        .build_point()
        .expect("grounded wye point");
    let branches = pt
        .try_extract_load_branch_powers()
        .expect("grounded wye branch extraction succeeds");
    assert_eq!(branches.len(), 6);
    assert_eq!(
        branches[0],
        (
            LoadBranchId::new("wye3", 0, "1", Some("4".to_owned())).unwrap(),
            10_000.0,
            5_000.0
        )
    );
    assert_eq!(
        branches[3],
        (
            LoadBranchId::new("wye_imp", 0, "1", None).unwrap(),
            6_000.0,
            2_000.0
        )
    );

    // Nonzero return conductor power on grounded return is rejected.
    let bad_ret_pt = MulticonductorOperatingPointBuilder::for_point(wye_net)
        .load_active_powers(vec![
            10_000.0, 11_000.0, 12_000.0, 1.0, 6_000.0, 6_000.0, 6_000.0,
        ])
        .load_reactive_powers(vec![
            5_000.0, 5_500.0, 6_000.0, 0.0, 2_000.0, 2_000.0, 2_000.0,
        ])
        .build_point()
        .expect("point builds");
    let err = bad_ret_pt
        .try_extract_load_branch_powers()
        .expect_err("nonzero return power must fail");
    assert_eq!(
        error_code(&err),
        "BUILD.OPERATING_POINT.BRANCH_CONVERSION_AMBIGUOUS"
    );

    // Delta load is rejected because conductor powers do not uniquely identify coil powers.
    let delta_net = parse_static_dss(
        "Clear\n\
         New Circuit.c basekv=12.47 pu=1.0 phases=3 bus1=src\n\
         New Line.l1 bus1=src.1.2.3 bus2=ldbus.1.2.3 phases=3 r1=0.05 x1=0.1 length=1 units=km\n\
         New Load.d3 bus1=ldbus.1.2.3 phases=3 conn=delta kv=12.47 kw=30 kvar=15\n",
    );
    let delta_pt = MulticonductorOperatingPointBuilder::for_point(delta_net)
        .load_active_powers(vec![10_000.0, 10_000.0, 10_000.0])
        .load_reactive_powers(vec![5_000.0, 5_000.0, 5_000.0])
        .build_point()
        .expect("delta point builds");
    let err = delta_pt
        .try_extract_load_branch_powers()
        .expect_err("delta extraction must fail");
    assert_eq!(
        error_code(&err),
        "BUILD.OPERATING_POINT.BRANCH_CONVERSION_AMBIGUOUS"
    );

    // Ungrounded explicit-neutral wye (node 4) is rejected.
    let ungrounded_wye_net = parse_static_dss(
        "Clear\n\
         New Circuit.c basekv=12.47 pu=1.0 phases=3 bus1=src\n\
         New Line.l1 bus1=src.1.2.3 bus2=ldbus.1.2.3 phases=3 r1=0.05 x1=0.1 length=1 units=km\n\
         New Load.uwye bus1=ldbus.1.2.3.4 phases=3 conn=wye kv=12.47 kw=30 kvar=15\n",
    );
    let uwye_pt = MulticonductorOperatingPointBuilder::for_point(ungrounded_wye_net)
        .load_active_powers(vec![10_000.0, 10_000.0, 10_000.0, 0.0])
        .load_reactive_powers(vec![5_000.0, 5_000.0, 5_000.0, 0.0])
        .build_point()
        .expect("ungrounded wye point builds");
    let err = uwye_pt
        .try_extract_load_branch_powers()
        .expect_err("ungrounded explicit neutral extraction must fail");
    assert_eq!(
        error_code(&err),
        "BUILD.OPERATING_POINT.BRANCH_CONVERSION_AMBIGUOUS"
    );

    // Phase-to-phase single-phase load (bus1=ldbus.1.2) is rejected.
    let ll_net = parse_static_dss(
        "Clear\n\
         New Circuit.c basekv=12.47 pu=1.0 phases=3 bus1=src\n\
         New Line.l1 bus1=src.1.2.3 bus2=ldbus.1.2.3 phases=3 r1=0.05 x1=0.1 length=1 units=km\n\
         New Load.ll1 bus1=ldbus.1.2 phases=1 conn=delta kv=12.47 kw=12 kvar=4\n",
    );
    let ll_pt = MulticonductorOperatingPointBuilder::for_point(ll_net)
        .load_active_powers(vec![6_000.0, 6_000.0])
        .load_reactive_powers(vec![2_000.0, 2_000.0])
        .build_point()
        .expect("phase-to-phase point builds");
    let err = ll_pt
        .try_extract_load_branch_powers()
        .expect_err("phase-to-phase extraction must fail");
    assert_eq!(
        error_code(&err),
        "BUILD.OPERATING_POINT.BRANCH_CONVERSION_AMBIGUOUS"
    );
}

#[test]
fn step_schedules_distinguish_daily_yearly_dutycycle_and_time_modes() {
    let net = parse_static_dss(
        "Clear\n\
         New Circuit.c basekv=12.47 pu=1.0 phases=3 bus1=src\n\
         New Line.l1 bus1=src.1.2.3 bus2=b1.1.2.3 phases=3 r1=0.05 x1=0.1 length=1 units=km\n\
         New Load.ld1 bus1=b1.1.2.3 phases=3 conn=wye kv=12.47 kw=30 kvar=15\n",
    );
    let bindings = vec![McLoadSimulationBinding::new("ld1", 30.0, 15.0)];
    let t0 = SimulationInstant::from_hour_and_seconds(1, 30.5).unwrap(); // 3630.5 s
    let dt = SimulationDuration::from_seconds_f64(900.25).unwrap();

    for mode in [
        McSimulationMode::Daily,
        McSimulationMode::Yearly,
        McSimulationMode::Dutycycle,
    ] {
        let settings = McSimulationSettings::new(mode, dt, 3).with_initial_time(t0);
        let sim = McSequentialSimulation::new(
            net.clone(),
            Vec::new(),
            Vec::new(),
            bindings.clone(),
            settings,
            Vec::new(),
        )
        .expect("sim builds");
        let s0 = sim.step_schedule(0).unwrap();
        assert_eq!(s0.sample_time, t0.checked_add(dt).unwrap());
        assert_eq!(s0.next_clock, t0.checked_add(dt).unwrap());
        assert_eq!(s0.interval_duration, dt);

        let s2 = sim.step_schedule(2).unwrap();
        assert_eq!(s2.sample_time, t0.checked_advance(dt, 3).unwrap());
        assert_eq!(sim.clock_after_run(), s2.next_clock);
        assert!(sim.step_schedule(3).is_err());
    }

    // Time mode samples at current clock (`t0 + k*dt`) and advances clock to `t0 + (k+1)*dt`.
    for cls in [
        McShapeClass::Daily,
        McShapeClass::Yearly,
        McShapeClass::Duty,
        McShapeClass::None,
    ] {
        let settings = McSimulationSettings::new(McSimulationMode::Time, dt, 3)
            .with_shape_class(cls)
            .with_initial_time(t0);
        let sim = McSequentialSimulation::new(
            net.clone(),
            Vec::new(),
            Vec::new(),
            bindings.clone(),
            settings,
            Vec::new(),
        )
        .expect("time sim builds");
        let s0 = sim.step_schedule(0).unwrap();
        assert_eq!(s0.sample_time, t0);
        assert_eq!(s0.next_clock, t0.checked_add(dt).unwrap());

        let s2 = sim.step_schedule(2).unwrap();
        assert_eq!(s2.sample_time, t0.checked_advance(dt, 2).unwrap());
        assert_eq!(s2.next_clock, t0.checked_advance(dt, 3).unwrap());
        assert_eq!(sim.clock_after_run(), s2.next_clock);
    }

    // N = 0 produces zero steps without error and keeps final clock == t0.
    let zero_steps = McSequentialSimulation::new(
        net,
        Vec::new(),
        Vec::new(),
        bindings,
        McSimulationSettings::new(McSimulationMode::Daily, dt, 0).with_initial_time(t0),
        Vec::new(),
    )
    .expect("N = 0 builds");
    assert_eq!(zero_steps.clock_after_run(), t0);
    assert!(zero_steps.step_schedule(0).is_err());
}

#[test]
#[allow(clippy::too_many_lines, clippy::cast_precision_loss)]
fn evaluate_loads_covers_status_growth_useactual_multiphase_and_zero_allocation_invariants() {
    let dss = "\
Clear
New Circuit.simtest basekv=12.47 pu=1.0 phases=3 bus1=src
New Line.l1 bus1=src.1.2.3 bus2=b1.1.2.3 phases=3 r1=0.02 x1=0.05 length=1 units=km
New LoadShape.s_mult npts=4 interval=1 mult=(0.5 1.0 1.5 2.0) qmult=(0.25 0.5 0.75 1.0)
New LoadShape.s_act_pf npts=2 interval=1 mult=(18.0 36.0) useactual=yes
New LoadShape.s_act_kvar npts=2 interval=1 mult=(18.0 36.0) useactual=yes
New GrowthShape.g_custom npts=2 year=(1 3) mult=(1.10 1.20)
New Load.wye_en bus1=b1.1.2.3.4 phases=3 conn=wye kv=12.47 kw=30 kvar=12 daily=s_mult growth=g_custom
New Load.delta3 bus1=b1.1.2.3 phases=3 conn=delta kv=12.47 kw=60 kvar=30 status=exempt daily=s_mult
New Load.fixed1 bus1=b1.1 phases=1 conn=wye kv=7.2 kw=10 kvar=5 status=fixed daily=s_mult
New Load.act_pf bus1=b1.2 phases=1 conn=wye kv=7.2 kw=10 pf=0.8 daily=s_act_pf
New Load.act_kvar bus1=b1.3 phases=1 conn=wye kv=7.2 kw=10 kvar=7 daily=s_act_kvar
Set mode=daily stepsize=1h number=4 year=3 loadmult=1.5 %growth=5.0 controlmode=off
Solve
";
    let sim = McSequentialSimulation::from_dss_source_with_options(
        dss_source(dss),
        &DssSimulationImportOptions::default()
            .with_load_law_policy(LoadLawQualificationPolicy::QualifiedDssSubset),
    )
    .expect("dss simulation imports")
    .into_value();

    // Base network powers stay unmodified across repeated evaluations.
    let initial_p_nom: Vec<Vec<f64>> = sim
        .network()
        .loads()
        .iter()
        .map(|l| l.p_nom.clone())
        .collect();

    // Step 0 in Daily mode evaluates at t = 1h (sample 0 of 1-based fixed-interval shapes):
    // - s_mult at t=1h -> p_mult = 0.5, q_mult = 0.25
    // - g_custom at year=3 compounds transitions 1..3 (years 1 and 2): 1.10 * 1.10 = 1.21
    // - default %growth=5% at year=3 -> (1.05)^2 = 1.1025
    // - loadmult = 1.5
    let step0 = sim.step_schedule(0).unwrap();
    assert!((step0.sample_time.as_seconds_f64() - 3600.0).abs() < 1e-12);
    let eval0 = sim.evaluate_loads_at(step0.sample_time).unwrap();

    // Load 0: wye_en (3 branches: 1->4, 2->4, 3->4, NOT 4 conductors!).
    // Variable: total_kw = 30 * 0.5 * 1.5 * 1.21 = 27.225 kW => 9_075 W per branch.
    // total_kvar = 12 * 0.25 * 1.5 * 1.21 = 5.445 kvar => 1_815 var per branch.
    let wye_branches: Vec<_> = eval0
        .iter()
        .filter(|e| e.branch.load() == "wye_en")
        .collect();
    assert_eq!(wye_branches.len(), 3);
    for b in &wye_branches {
        assert!((b.p_w - 9_075.0).abs() < 1e-9, "got {}", b.p_w);
        assert!((b.q_var - 1_815.0).abs() < 1e-9, "got {}", b.q_var);
    }

    // Load 1: delta3 (3 branches: 1->2, 2->3, 3->1), status=Exempt in Daily mode:
    // Exempt ignores loadmult (1.5) in Daily mode, applies profile (0.5, 0.25) and default growth (1.1025).
    // total_kw = 60 * 0.5 * 1.0 * 1.1025 = 33.075 kW => 11_025 W per coil.
    // total_kvar = 30 * 0.25 * 1.0 * 1.1025 = 8.26875 kvar => 2_756.25 var per coil.
    let delta_branches: Vec<_> = eval0
        .iter()
        .filter(|e| e.branch.load() == "delta3")
        .collect();
    assert_eq!(delta_branches.len(), 3);
    for b in &delta_branches {
        assert!((b.p_w - 11_025.0).abs() < 1e-9, "got {}", b.p_w);
        assert!((b.q_var - 2_756.25).abs() < 1e-9, "got {}", b.q_var);
    }

    // Load 2: fixed1 (1 branch), status=Fixed:
    // Ignores profile and loadmult; applies default growth (1.1025) to static base (10 kW, 5 kvar).
    let fixed_branch = eval0
        .iter()
        .find(|e| e.branch.load() == "fixed1")
        .expect("fixed1 branch");
    assert!((fixed_branch.p_w - 11_025.0).abs() < 1e-9);
    assert!((fixed_branch.q_var - 5_512.5).abs() < 1e-9);

    // Load 3: act_pf (UseActual without qmult, pf=0.8 specified):
    // Ignores loadmult and growth! At t=1h, P = 18.0 kW = 18_000 W, Q = 18_000 * tan(acos(0.8)) = 13_500 var.
    let act_pf_branch = eval0
        .iter()
        .find(|e| e.branch.load() == "act_pf")
        .expect("act_pf branch");
    assert!((act_pf_branch.p_w - 18_000.0).abs() < 1e-9);
    assert!((act_pf_branch.q_var - 13_500.0).abs() < 1e-7);

    // Load 4: act_kvar (UseActual without qmult, explicit kvar specified):
    // Absent UseActual Q channel evaluates to 0.0 var!
    let act_kvar_branch = eval0
        .iter()
        .find(|e| e.branch.load() == "act_kvar")
        .expect("act_kvar branch");
    assert!((act_kvar_branch.p_w - 18_000.0).abs() < 1e-9);
    assert!(act_kvar_branch.q_var.abs() < 1e-12);

    // Verify Yearly mode Exempt compatibility rule: Yearly mode DOES apply load_multiplier to Exempt loads!
    let yearly_settings = McSimulationSettings::new(
        McSimulationMode::Yearly,
        SimulationDuration::from_seconds_f64(3600.0).unwrap(),
        4,
    )
    .with_year(3)
    .with_load_multiplier(1.5)
    .with_default_growth_percent(5.0)
    .with_load_law_policy(LoadLawQualificationPolicy::QualifiedDssSubset);
    let yearly_sim = McSequentialSimulation::new(
        sim.network().clone(),
        sim.load_profiles().to_vec(),
        sim.growth_profiles().to_vec(),
        sim.bindings().to_vec(),
        yearly_settings,
        Vec::new(),
    )
    .expect("yearly sim builds");
    let yearly_eval0 = yearly_sim.evaluate_loads_at(step0.sample_time).unwrap();
    let yearly_delta = yearly_eval0
        .iter()
        .find(|e| e.branch.load() == "delta3")
        .unwrap();
    assert!((yearly_delta.p_w - 11_025.0 * 1.5).abs() < 1e-9);

    // Verify zero heap allocations and zero drift across 1,000 hot-loop evaluations.
    let mut scratch = vec![(0.0_f64, 0.0_f64); sim.load_branches().len()];
    sim.evaluate_loads_into(step0.sample_time, &mut scratch)
        .unwrap();
    let first_snapshot = scratch.clone();

    count_this_thread();
    let before = ALLOCS.load(Ordering::Relaxed);
    for k in 0..1_000_u64 {
        let t = SimulationInstant::from_seconds_f64((k % 4 + 1) as f64 * 3600.0).unwrap();
        sim.evaluate_loads_into(t, &mut scratch).unwrap();
        std::hint::black_box(&scratch);
    }
    sim.evaluate_loads_into(step0.sample_time, &mut scratch)
        .unwrap();
    let after = ALLOCS.load(Ordering::Relaxed);
    stop_counting_this_thread();

    assert_eq!(after - before, 0, "evaluate_loads_into must not allocate");
    assert_eq!(scratch, first_snapshot, "zero cumulative base-power drift");
    let after_p_nom: Vec<Vec<f64>> = sim
        .network()
        .loads()
        .iter()
        .map(|l| l.p_nom.clone())
        .collect();
    assert_eq!(after_p_nom, initial_p_nom);
}

#[test]
fn duty_fallback_and_to_mc_ac_pf_at_preserve_expected_projection_and_diagnostics() {
    let net = parse_static_dss(
        "Clear\n\
         New Circuit.c basekv=12.47 pu=1.0 phases=3 bus1=src\n\
         New Line.l1 bus1=src.1.2.3 bus2=b1.1.2.3 phases=3 r1=0.05 x1=0.1 length=1 units=km\n\
         New Load.ld1 bus1=b1.1.2.3 phases=3 conn=wye kv=12.47 kw=30 kvar=15\n",
    );
    let daily_prof = DistLoadProfile::new(
        "daily_fallback",
        DistProfileSchedule::FixedInterval {
            step: SimulationDuration::from_seconds_f64(1.0).unwrap(),
        },
        Arc::from([2.0, 0.5]),
        None,
        DistProfileMeaning::Multiplier,
        DistProfilePrecision::Float64,
        DistSamplingPolicy::OpenDssCapiV014,
    )
    .unwrap();
    let binding = McLoadSimulationBinding::new("ld1", 30.0, 15.0)
        .with_reactive_spec(McLoadReactiveSpec::Kilovars { kvar: 15.0 })
        .with_status(McLoadStatus::Variable)
        .with_daily_profile(Some("daily_fallback".to_owned()));
    let settings = McSimulationSettings::new(
        McSimulationMode::Dutycycle,
        SimulationDuration::from_seconds_f64(1.0).unwrap(),
        2,
    );
    let sim = McSequentialSimulation::new(
        net,
        vec![daily_prof],
        Vec::new(),
        vec![binding],
        settings,
        vec![
            McObservationRequest::AllTerminalVoltages,
            McObservationRequest::LoadPowers {
                loads: vec!["ld1".to_owned()],
            },
        ],
    )
    .expect("duty sim with daily fallback builds");

    // Step 0 in Dutycycle evaluates at t = 1.0 s -> daily_fallback[0] = 2.0 -> 60 kW / 3 = 20_000 W/phase.
    let s0 = sim.step_schedule(0).unwrap();
    let (pf, diags) = sim.to_mc_ac_pf_at(s0.sample_time).unwrap();
    assert_eq!(
        pf.network().loads()[0].p_nom,
        vec![20_000.0, 20_000.0, 20_000.0]
    );
    assert_eq!(
        pf.network().loads()[0].q_nom,
        vec![10_000.0, 10_000.0, 10_000.0]
    );
    assert!(
        diags
            .iter()
            .any(|d| d.code() == "TRANSFORM.INSTANCE.DATA_DISCARDED"),
        "expected TRANSFORM.INSTANCE.DATA_DISCARDED, got {diags:?}"
    );

    // Invalid observation target is rejected with BUILD.INSTANCE.SHAPE_MISMATCH.
    let err = sim
        .with_observations(vec![McObservationRequest::LineFlows {
            lines: vec!["nonexistent_line".to_owned()],
        }])
        .expect_err("unknown line in observation must fail");
    assert_eq!(error_code(&err), "BUILD.INSTANCE.SHAPE_MISMATCH");
}

#[test]
#[allow(clippy::too_many_lines)]
fn unbalanced_branch_shares_zero_base_useactual_and_base_mismatch_validation() {
    let mut net = parse_static_dss(
        "Clear\n\
         New Circuit.c basekv=12.47 pu=1.0 phases=3 bus1=src\n\
         New Line.l1 bus1=src.1.2.3 bus2=b1.1.2.3 phases=3 r1=0.05 x1=0.1 length=1 units=km\n\
         New Load.unbal bus1=b1.1.2.3 phases=3 conn=wye kv=12.47 kw=1.5 kvar=0.6 vminpu=0.8 vmaxpu=1.2\n\
         New Load.zero_base bus1=b1.1.2.3 phases=3 conn=wye kv=12.47 kw=0 kvar=0 vminpu=0.8 vmaxpu=1.2\n",
    );
    // Make `unbal` explicitly unbalanced across phases: [1000, 0, 500] W and [400, 0, 200] var.
    net.loads_mut()[0].p_nom = vec![1_000.0, 0.0, 500.0];
    net.loads_mut()[0].q_nom = vec![400.0, 0.0, 200.0];
    net.loads_mut()[1].p_nom = vec![0.0, 0.0, 0.0];
    net.loads_mut()[1].q_nom = vec![0.0, 0.0, 0.0];

    let mult_prof = DistLoadProfile::new(
        "s_mult",
        DistProfileSchedule::FixedInterval {
            step: SimulationDuration::from_seconds_f64(3_600.0).unwrap(),
        },
        Arc::from([1.0, 2.0]),
        Some(Arc::from([1.0, 2.0])),
        DistProfileMeaning::Multiplier,
        DistProfilePrecision::Float64,
        DistSamplingPolicy::OpenDssCapiV014,
    )
    .unwrap();
    let act_prof = DistLoadProfile::new(
        "s_act",
        DistProfileSchedule::FixedInterval {
            step: SimulationDuration::from_seconds_f64(3_600.0).unwrap(),
        },
        Arc::from([3.0, 6.0]),
        Some(Arc::from([1.2, 2.4])),
        DistProfileMeaning::ActualKilowattsKilovars,
        DistProfilePrecision::Float64,
        DistSamplingPolicy::OpenDssCapiV014,
    )
    .unwrap();

    // Mismatched base_kw is rejected at construction.
    let bad_binding = McLoadSimulationBinding::new("unbal", 3.0, 0.6);
    let zero_binding = McLoadSimulationBinding::new("zero_base", 0.0, 0.0);
    let settings = McSimulationSettings::new(
        McSimulationMode::Daily,
        SimulationDuration::from_seconds_f64(3_600.0).unwrap(),
        2,
    );
    let mismatch_err = McSequentialSimulation::new(
        net.clone(),
        vec![mult_prof.clone(), act_prof.clone()],
        Vec::new(),
        vec![bad_binding, zero_binding.clone()],
        settings.clone(),
        Vec::new(),
    )
    .expect_err("binding base_kw disagreeing with sum(p_nom) must fail");
    assert_eq!(
        error_code(&mismatch_err),
        "BUILD.INSTANCE.SIMULATION_INVALID"
    );

    // Matching bindings preserve unbalanced per-branch shares under both Multiplier and UseActual,
    // while zero-base loads fall back to an even split under UseActual.
    let unbal_mult = McLoadSimulationBinding::new("unbal", 1.5, 0.6)
        .with_daily_profile(Some("s_mult".to_owned()));
    let zero_act = zero_binding.with_daily_profile(Some("s_act".to_owned()));
    let sim = McSequentialSimulation::new(
        net.clone(),
        vec![mult_prof, act_prof.clone()],
        Vec::new(),
        vec![unbal_mult, zero_act],
        settings.clone(),
        Vec::new(),
    )
    .expect("matching unbalanced bindings succeed");

    // Step 0 (`t = 3600 s`): multiplier = 1.0 => exact [1000, 0, 500] W and [400, 0, 200] var;
    // zero_base under UseActual = (3.0 kW, 1.2 kvar) => even [1000, 1000, 1000] W and [400, 400, 400] var.
    let t0 = sim.step_schedule(0).unwrap().sample_time;
    let (pf0, _) = sim.to_mc_ac_pf_at(t0).unwrap();
    assert_eq!(pf0.network().loads()[0].p_nom, vec![1_000.0, 0.0, 500.0]);
    assert_eq!(pf0.network().loads()[0].q_nom, vec![400.0, 0.0, 200.0]);
    assert_eq!(
        pf0.network().loads()[1].p_nom,
        vec![1_000.0, 1_000.0, 1_000.0]
    );
    assert_eq!(pf0.network().loads()[1].q_nom, vec![400.0, 400.0, 400.0]);

    // Step 1 (`t = 7200 s`): multiplier = 2.0 => [2000, 0, 1000] W and [800, 0, 400] var.
    let t1 = sim.step_schedule(1).unwrap().sample_time;
    let (pf1, _) = sim.to_mc_ac_pf_at(t1).unwrap();
    assert_eq!(pf1.network().loads()[0].p_nom, vec![2_000.0, 0.0, 1_000.0]);
    assert_eq!(pf1.network().loads()[0].q_nom, vec![800.0, 0.0, 400.0]);

    // Unbalanced load under UseActual (3.0 kW, 1.2 kvar) also scales by its [2/3, 0, 1/3] shares.
    let unbal_act = McLoadSimulationBinding::new("unbal", 1.5, 0.6)
        .with_daily_profile(Some("s_act".to_owned()));
    let sim_act = McSequentialSimulation::new(
        net.clone(),
        vec![act_prof],
        Vec::new(),
        vec![
            unbal_act,
            McLoadSimulationBinding::new("zero_base", 0.0, 0.0),
        ],
        settings,
        Vec::new(),
    )
    .unwrap();
    let eval_act = sim_act.evaluate_loads_at(t0).unwrap();
    let unbal_p: Vec<f64> = eval_act
        .iter()
        .filter(|e| e.branch.load() == "unbal")
        .map(|e| e.p_w)
        .collect();
    assert!((unbal_p[0] - 2_000.0).abs() < 1e-9);
    assert!(unbal_p[1].abs() < 1e-12);
    assert!((unbal_p[2] - 1_000.0).abs() < 1e-9);

    // `with_network` rejects an edited network whose p_nom sum no longer matches binding.base_kw,
    // while accepting an edited network that redistributes power across branches with the same sum.
    let mut edited_total = net.clone();
    edited_total.loads_mut()[0].p_nom = vec![2_000.0, 0.0, 500.0];
    let rebind_err = sim
        .clone()
        .with_network(edited_total)
        .expect_err("changing network load sum without updating binding must fail");
    assert_eq!(error_code(&rebind_err), "BUILD.INSTANCE.SIMULATION_INVALID");

    let mut redistributed = net;
    redistributed.loads_mut()[0].p_nom = vec![300.0, 1_200.0, 0.0];
    let rebound = sim
        .with_network(redistributed)
        .expect("redistributing branch shares with unchanged total succeeds");
    let (pf_rebound, _) = rebound.to_mc_ac_pf_at(t1).unwrap();
    assert_eq!(
        pf_rebound.network().loads()[0].p_nom,
        vec![600.0, 2_400.0, 0.0]
    );
}

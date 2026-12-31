//! Matrix builder throughput. Run with `cargo bench -p powerio-matrix --bench matrix`.
//!
//! These benches time derived matrix construction from an already parsed and
//! indexed network. Parser throughput lives in `powerio-tx/benches/parse.rs`; this
//! file answers whether the sparse builders themselves changed.
//!
//! The benches hold `b = 1/x` so a timing series stays comparable across the
//! 0.9.0 branch susceptance formula change.

use criterion::{Criterion, criterion_group, criterion_main};
use powerio_matrix::matrix::{
    BranchSusceptanceFormula, BuildOptions, calc_adjacency_matrix, calc_admittance_matrix,
    calc_bdoubleprime_matrix, calc_bprime_matrix, calc_lacpf_matrix, calc_ptdf_lodf,
    calc_weighted_laplacian, ground_at_each,
};
use powerio_matrix::pipeline::{MatrixKind, Pipeline, RhsKind};
use powerio_matrix::{
    BalancedNetwork, DcOperators, IndexedNetwork, VoltageCoordinates, calc_power_flow_jacobian,
};
use powerio_prob::{AcPfInstance, DcPfInstance};
use std::hint::black_box;
use std::path::Path;

#[path = "../tests/common/jacobian.rs"]
mod jacobian;

fn parse_matpower(text: &str) -> Result<BalancedNetwork, powerio_core::Error> {
    let source = powerio_core::Source::from_memory("case.m", text.as_bytes().to_vec())?
        .with_format(powerio_core::FormatId::new("matpower")?);
    powerio_tx::parse(source).map(powerio_core::PioModule::into_value)
}

fn fixture(name: &str) -> String {
    assert!(matches!(name, "case9" | "case118" | "case2869pegase"));
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../tests/data")
        .join(format!("{name}.m"));
    std::fs::read_to_string(&path).unwrap_or_else(|error| {
        panic!(
            "read checkout-only benchmark fixture {}: {error}",
            path.display()
        )
    })
}

fn network(name: &str) -> powerio_matrix::BalancedNetwork {
    parse_matpower(&fixture(name)).unwrap_or_else(|e| panic!("parse {name}: {e}"))
}

fn bench_matrix_builders(c: &mut Criterion) {
    for case in ["case118", "case2869pegase"] {
        let net = network(case);
        let view = IndexedNetwork::new(&net);
        let opts = BuildOptions::default();

        c.bench_function(&format!("matrix_bprime_{case}"), |b| {
            b.iter(|| calc_bprime_matrix(black_box(&view), black_box(&opts)).unwrap());
        });
        c.bench_function(&format!("matrix_bdoubleprime_{case}"), |b| {
            b.iter(|| calc_bdoubleprime_matrix(black_box(&view), black_box(&opts)).unwrap());
        });
        c.bench_function(&format!("matrix_ybus_{case}"), |b| {
            b.iter(|| calc_admittance_matrix(black_box(&view), black_box(&opts)).unwrap());
        });
        c.bench_function(&format!("matrix_lacpf_{case}"), |b| {
            b.iter(|| calc_lacpf_matrix(black_box(&view), black_box(&opts)).unwrap());
        });
        c.bench_function(&format!("matrix_adjacency_{case}"), |b| {
            b.iter(|| calc_adjacency_matrix(black_box(&view)).unwrap());
        });
    }
}

fn bench_jacobian(c: &mut Criterion) {
    for case in ["case9", "case118", "case2869pegase"] {
        let net = network(case);
        let n = net.buses().len();
        let mut edited = net.clone();
        edited.loads_mut()[0].p += 17.0;
        let original = AcPfInstance::from_network(net).unwrap();
        let instance = AcPfInstance::from_network(edited).unwrap();
        let initial = jacobian::operating_point(original.network(), "0");
        let point = jacobian::operating_point(instance.network(), "1");
        let polar = VoltageCoordinates::Polar;
        let mut jac = calc_power_flow_jacobian(&original, &initial, polar).unwrap();
        // Check a load-only edit from an independent series before timing it.
        jac.update(&instance, &point).unwrap();
        let mut fresh = calc_power_flow_jacobian(&instance, &point, polar).unwrap();
        assert_eq!(jac.matrix(), fresh.matrix());

        // Force the structural fallback with independent table allocations.
        let mut separate = network(case);
        separate.loads_mut()[0].p += 17.0;
        let separate = AcPfInstance::from_network(separate).unwrap();
        jac.update(&separate, &point).unwrap();
        assert_eq!(jac.matrix(), fresh.matrix());

        let vm = vec![1.01; n];
        let va = vec![0.12; n];
        let injection = jac.calc_bus_power_injection(&vm, &va).unwrap();
        fresh.update_from_voltages(&vm, &va).unwrap();
        jac.update_from_injection(&injection).unwrap();
        assert_eq!(jac.matrix(), fresh.matrix());

        c.bench_function(&format!("jacobian_rebuild_{case}"), |b| {
            b.iter(|| {
                calc_power_flow_jacobian(black_box(&instance), black_box(&point), polar).unwrap()
            });
        });
        c.bench_function(&format!("jacobian_instance_{case}"), |b| {
            b.iter(|| {
                black_box(&mut jac)
                    .update(black_box(&instance), black_box(&point))
                    .unwrap();
            });
        });
        c.bench_function(&format!("jacobian_independent_{case}"), |b| {
            b.iter(|| {
                black_box(&mut jac)
                    .update(black_box(&separate), black_box(&point))
                    .unwrap();
            });
        });
        c.bench_function(&format!("jacobian_voltages_{case}"), |b| {
            b.iter(|| {
                black_box(&mut jac)
                    .update_from_voltages(black_box(&vm), black_box(&va))
                    .unwrap();
            });
        });
        c.bench_function(&format!("jacobian_injection_{case}"), |b| {
            b.iter(|| {
                black_box(&mut jac)
                    .update_from_injection(black_box(&injection))
                    .unwrap();
            });
        });
    }
}

fn bench_dc_scenarios(c: &mut Criterion) {
    let net = network("case118");
    let instances: Vec<_> = (0..1000)
        .map(|k| {
            let mut edited = net.clone();
            edited.loads_mut()[0].p += f64::from(k) / 100.0;
            DcPfInstance::from_network(edited).unwrap()
        })
        .collect();
    c.bench_function("dc_single_case118", |b| {
        b.iter(|| {
            DcOperators::build(black_box(&instances[0]))
                .unwrap()
                .calc_reference_constrained_system()
                .unwrap()
        });
    });
    c.bench_function("dc_batch_1000_case118", |b| {
        b.iter(|| {
            let mut ops = DcOperators::build(black_box(&instances[0])).unwrap();
            black_box(ops.calc_reference_constrained_system().unwrap());
            for instance in &instances[1..] {
                ops.update(black_box(instance)).unwrap();
                black_box(ops.calc_reference_constrained_system().unwrap());
            }
        });
    });
    c.bench_function("dc_rhs_1000_case118", |b| {
        b.iter(|| {
            let mut ops = DcOperators::build(black_box(&instances[0])).unwrap();
            black_box(ops.reference_constrained_matrix().unwrap());
            black_box(ops.reference_constrained_rows().unwrap());
            black_box(ops.calc_reference_constrained_rhs().unwrap());
            for instance in &instances[1..] {
                ops.update(black_box(instance)).unwrap();
                black_box(ops.calc_reference_constrained_rhs().unwrap());
            }
        });
    });
}

fn bench_dcopf_parts(c: &mut Criterion) {
    let net = network("case118");
    let view = IndexedNetwork::new(&net);
    let instance = DcPfInstance::from_network(net.clone())
        .unwrap()
        .with_branch_susceptance_formula(BranchSusceptanceFormula::ReactanceOnly);
    let operators = DcOperators::build(&instance).unwrap();

    c.bench_function("dcopf_incidence_case118", |b| {
        b.iter(|| black_box(&operators).calc_incidence_matrix());
    });

    let incidence = operators.calc_incidence_matrix().transpose_view().to_csr();
    let weights = operators
        .calc_branch_susceptances()
        .iter()
        .map(|value| -*value)
        .collect::<Vec<_>>();
    c.bench_function("dcopf_laplacian_case118", |b| {
        b.iter(|| calc_weighted_laplacian(black_box(&incidence), black_box(&weights)));
    });
    let refs = view.reference_bus_indices();
    c.bench_function("dcopf_grounded_laplacian_case118", |b| {
        b.iter(|| {
            let l = calc_weighted_laplacian(&incidence, &weights);
            ground_at_each(black_box(&l), black_box(&refs))
        });
    });
    c.bench_function("dcopf_branch_flow_matrix_case118", |b| {
        b.iter(|| black_box(&operators).calc_branch_flow_matrix());
    });
}

fn bench_dense_sensitivities(c: &mut Criterion) {
    let net = network("case118");
    let view = IndexedNetwork::new(&net);
    c.bench_function("sensitivity_ptdf_lodf_case118", |b| {
        b.iter(|| {
            calc_ptdf_lodf(
                black_box(&view),
                black_box(BranchSusceptanceFormula::ReactanceOnly),
            )
            .unwrap()
        });
    });
}

fn bench_pipeline_paths(c: &mut Criterion) {
    // The writer reserves its destination exclusively, and criterion invokes
    // the routine repeatedly across warmup and measurement, so every run
    // writes into a fresh, process-uniquely named subdirectory.
    static PIPELINE_RUN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let net = network("case2869pegase");
    let out = tempfile::tempdir().expect("create benchmark output directory");
    let pipeline = Pipeline {
        matrices: vec![MatrixKind::YbusG, MatrixKind::YbusB],
        options: BuildOptions::default(),
        rhs: RhsKind::None,
        rng_seed: 0,
        source_file: None,
    };

    c.bench_function("pipeline_ybus_pair_case2869pegase", |b| {
        b.iter(|| {
            let n = PIPELINE_RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = out.path().join(n.to_string());
            std::fs::create_dir(&dir).unwrap();
            let outputs = pipeline.run(black_box(&net), black_box(&dir)).unwrap();
            black_box(outputs.files.len());
        });
    });
}

criterion_group!(
    benches,
    bench_matrix_builders,
    bench_jacobian,
    bench_dc_scenarios,
    bench_dcopf_parts,
    bench_dense_sensitivities,
    bench_pipeline_paths
);
criterion_main!(benches);

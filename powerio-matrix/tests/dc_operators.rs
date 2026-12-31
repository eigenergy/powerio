//! The DC operator surface: PowerModels signs, the branch flow identity
//! `p_branch = -Bf va + b .* shift`, stable axis mappings that survive source
//! row reordering, formula-selective guards (#324), and injection updates
//! that reconstruct no network dependent matrix.

use powerio_core::Source;
use powerio_matrix::{AnalysisBranchSource, DcOperators};
use powerio_prob::{DcPfInstance, merge_zero_impedance_buses};
use powerio_tx::{
    BalancedNetwork, Branch, BranchSusceptanceFormula, Bus, BusId, BusType, Impedance,
    SourceFormat, Transformer3W, Winding,
};

fn case9() -> BalancedNetwork {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/data/case9.m");
    powerio_tx::parse(Source::open(path).unwrap())
        .expect("case9 parses")
        .into_value()
}

fn case118() -> BalancedNetwork {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/data/case118.m");
    powerio_tx::parse(Source::open(path).unwrap())
        .expect("case118 parses")
        .into_value()
}

fn dense(matrix: &powerio_matrix::SparseMatrix) -> Vec<Vec<f64>> {
    let mut out = vec![vec![0.0; matrix.cols()]; matrix.rows()];
    for (row, row_vec) in matrix.outer_iterator().enumerate() {
        for (column, &value) in row_vec.iter() {
            out[row][column] += value;
        }
    }
    out
}

/// Gaussian elimination with partial pivoting, for the small dense reduced
/// systems these tests solve directly instead of through any solver crate.
fn solve_dense(matrix: &[Vec<f64>], rhs: &[f64]) -> Vec<f64> {
    let n = rhs.len();
    let mut a = matrix.to_vec();
    let mut b = rhs.to_vec();
    for column in 0..n {
        let pivot = (column..n)
            .max_by(|&i, &j| a[i][column].abs().total_cmp(&a[j][column].abs()))
            .expect("column has at least one row");
        a.swap(column, pivot);
        b.swap(column, pivot);
        let diag = a[column][column];
        assert!(diag.abs() > 1e-12, "singular at column {column}");
        for row in (column + 1)..n {
            let factor = a[row][column] / diag;
            if factor == 0.0 {
                continue;
            }
            let (pivot_row, target_row) = {
                let value = a[column][column..n].to_vec();
                (value, &mut a[row][column..n])
            };
            for (target, pivot) in target_row.iter_mut().zip(pivot_row.iter()) {
                *target -= factor * pivot;
            }
            b[row] -= factor * b[column];
        }
    }
    let mut x = vec![0.0; n];
    for row in (0..n).rev() {
        let sum: f64 = ((row + 1)..n).map(|col| a[row][col] * x[col]).sum();
        x[row] = (b[row] - sum) / a[row][row];
    }
    x
}

/// `(row, angle radians)` for every reference bus, in bus table order, read
/// straight from the network rather than any stored operator data.
fn reference_rows_radians(net: &BalancedNetwork) -> Vec<(usize, f64)> {
    net.buses()
        .iter()
        .enumerate()
        .filter(|(_, bus)| bus.kind == BusType::Ref)
        .map(|(row, bus)| (row, bus.va.to_radians()))
        .collect()
}

/// The grounded rhs at a retained bus row, oracle spelling: `p - p_shift -
/// L(row, :) * va` restricted to the reference columns, with `L = -B` taken
/// from the already validated public susceptance matrix rather than any data
/// the reference coupling fix touches. Matches MATPOWER's dcpf.m
/// `Pbus(pvpq) - B(pvpq,ref)*Va0(ref)`, generalized to any number of
/// reference buses in one island.
fn independent_grounded_rhs(
    public_b: &[Vec<f64>],
    p: &[f64],
    shift: &[f64],
    references: &[(usize, f64)],
    row: usize,
) -> f64 {
    let coupling: f64 = references
        .iter()
        .map(|&(reference_row, va_ref)| -public_b[row][reference_row] * va_ref)
        .sum();
    p[row] - shift[row] - coupling
}

#[test]
fn public_susceptances_carry_powermodels_signs() {
    let net = case9();
    let instance = DcPfInstance::from_network(net.clone()).unwrap();
    let operators = DcOperators::build(&instance).unwrap();

    assert_eq!(operators.bus_ids().len(), net.buses().len());
    assert_eq!(operators.branch_identities().len(), net.branches().len());
    for (column, branch) in net.branches().iter().enumerate() {
        let b = operators.calc_branch_susceptances()[column];
        // PowerModels: b = imag(inv(r + jx)) = -x/(r² + x²), negative for an
        // inductive branch.
        let expected = -branch.x / (branch.r * branch.r + branch.x * branch.x);
        assert!(
            (b - expected).abs() < 1e-12,
            "column {column}: {b} vs {expected}"
        );
        assert!(b < 0.0, "inductive branch column {column} is negative");
    }
}

#[test]
fn the_branch_flow_identity_holds() {
    let net = case9();
    let instance = DcPfInstance::from_network(net.clone()).unwrap();
    let operators = DcOperators::build(&instance).unwrap();
    let n = operators.bus_ids().len();
    let m = operators.branch_identities().len();

    // Any angle vector: the identity is linear algebra over the emitted
    // operators, so a synthetic assignment proves the spelling.
    let va: Vec<f64> = (0..n).map(|row| 0.01 * row as f64).collect();
    let bf = dense(&operators.calc_branch_flow_matrix());
    let b = operators.calc_branch_susceptances();
    let a = dense(&operators.calc_incidence_matrix());
    assert_eq!(a.len(), m);
    assert_eq!(a[0].len(), n);

    let calculated = operators.calc_branch_flow_dc(&va).unwrap();
    let calculated_bus = operators.calc_bus_injection_dc(&va).unwrap();

    for column in 0..m {
        // p_branch = -Bf va + b .* shift; case9 states no phase shifts, so
        // the shift term is zero and the flow is -(Bf va).
        let bf_va: f64 = (0..n)
            .map(|row| bf[column][row] * va[row])
            .collect::<Vec<_>>()
            .iter()
            .sum();
        let p_branch = -bf_va;
        assert!((calculated[column] - p_branch).abs() < 1e-12);
        // Independent spelling: the flow from angle difference over the
        // series reactance, f = (va_from - va_to) * (-b) for the PowerModels
        // sign of b.
        let from = (0..n).find(|&bus| a[column][bus] > 0.0).unwrap();
        let to = (0..n).find(|&bus| a[column][bus] < 0.0).unwrap();
        let direct = (va[from] - va[to]) * -b[column];
        assert!(
            (p_branch - direct).abs() < 1e-12,
            "column {column}: {p_branch} vs {direct}"
        );
    }

    let error = operators.calc_branch_flow_dc(&va[..n - 1]).unwrap_err();
    assert!(error.to_string().contains("voltage_angles has length"));

    // The nodal balance ties the two matrix operators together:
    // -B va + p_shift equals A * (-Bf va + b .* shift).
    let bus = dense(&operators.calc_bus_susceptance_matrix());
    let shift = operators.calc_bus_phase_shift_injection();
    for row in 0..n {
        let b_va: f64 = (0..n).map(|col| bus[row][col] * va[col]).sum();
        let mut through_branches = 0.0;
        for column in 0..m {
            let bf_va: f64 = (0..n).map(|k| bf[column][k] * va[k]).sum();
            through_branches += a[column][row] * -bf_va;
        }
        assert!(
            ((-b_va + shift[row]) - calculated_bus[row]).abs() < 1e-9,
            "row {row}: direct bus calculation"
        );
        assert!(
            (calculated_bus[row] - (through_branches + shift[row])).abs() < 1e-9,
            "row {row}"
        );
    }
    let error = operators.calc_bus_injection_dc(&va[..n - 1]).unwrap_err();
    assert!(error.to_string().contains("voltage_angles has length"));
}

#[test]
fn the_reference_constrained_system_solves_the_stated_problem() {
    let net = case9();
    let reference = reference_rows_radians(&net);
    assert_eq!(reference.len(), 1, "case9 has one reference");
    let (ref_row, va_ref) = reference[0];
    assert!(
        va_ref.abs() < f64::EPSILON,
        "case9 states its reference angle at zero"
    );

    let instance = DcPfInstance::from_network(net).unwrap();
    let operators = DcOperators::build(&instance).unwrap();
    let system = operators.calc_reference_constrained_system().unwrap();

    let n = operators.bus_ids().len();
    assert_eq!(system.retained_rows.len(), n - 1, "case9 has one reference");
    assert_eq!(system.rhs.len(), system.retained_rows.len());
    // The grounded matrix is the positive factor weight spelling: strictly
    // positive diagonal, symmetric, diagonally dominant.
    let grounded = dense(&system.matrix);
    for (row, values) in grounded.iter().enumerate() {
        assert!(values[row] > 0.0, "diagonal row {row}");
        let off: f64 = values
            .iter()
            .enumerate()
            .filter(|(column, _)| *column != row)
            .map(|(_, value)| value.abs())
            .sum();
        assert!(values[row] + 1e-9 >= off, "dominance row {row}");
        for (column, &value) in values.iter().enumerate() {
            assert!((value - grounded[column][row]).abs() < 1e-12, "symmetry");
        }
    }
    // Its entries are the negation of the public bus susceptance matrix at
    // the retained rows: the sign conversion happens at this fill only.
    let public = dense(&operators.calc_bus_susceptance_matrix());
    for (reduced_row, &row) in system.retained_rows.iter().enumerate() {
        for (reduced_col, &col) in system.retained_rows.iter().enumerate() {
            assert!(
                (grounded[reduced_row][reduced_col] + public[row][col]).abs() < 1e-12,
                "grounded is -B at ({row},{col})"
            );
        }
    }

    // Solving the system must reproduce the stated injections: reinstate the
    // fixed reference angle and check the full nodal balance at every
    // retained bus, not just that the matrix and rhs have the right shape.
    let solved = solve_dense(&grounded, &system.rhs);
    let mut va_full = vec![0.0; n];
    for (reduced, &row) in system.retained_rows.iter().enumerate() {
        va_full[row] = solved[reduced];
    }
    va_full[ref_row] = va_ref;
    let p = operators.bus_power_injection();
    let shift = operators.calc_bus_phase_shift_injection();
    for &row in &system.retained_rows {
        let b_va: f64 = (0..n).map(|col| public[row][col] * va_full[col]).sum();
        assert!(
            (-b_va + shift[row] - p[row]).abs() < 1e-9,
            "row {row} reproduces the stated injection"
        );
    }
}

#[test]
fn axis_mappings_survive_source_row_reordering() {
    let net = case9();
    // Give every branch a uid so identity is order free.
    let mut named = net.clone();
    for (row, branch) in named.branches_mut().iter_mut().enumerate() {
        branch.uid = Some(format!("branch-{row}"));
    }
    let mut named_reordered = named.clone();
    named_reordered.branches_mut().reverse();

    let a = DcOperators::build(&DcPfInstance::from_network(named).unwrap()).unwrap();
    let b = DcOperators::build(&DcPfInstance::from_network(named_reordered).unwrap()).unwrap();
    // The same identity resolves to the same susceptance whatever the source
    // row order.
    for (column, identity) in a.branch_identities().iter().enumerate() {
        let other = b
            .branch_identities()
            .iter()
            .position(|candidate| candidate == identity)
            .expect("identity survives reordering");
        assert!(
            (a.calc_branch_susceptances()[column] - b.calc_branch_susceptances()[other]).abs()
                < 1e-12,
            "{identity}"
        );
    }
}

#[test]
fn three_winding_transformer_windings_are_dc_operator_columns() {
    let mut net = BalancedNetwork::in_memory(
        "three-winding",
        100.0,
        vec![
            Bus::new(BusId(1), BusType::Ref, 230.0),
            Bus::new(BusId(2), BusType::Pq, 230.0),
            Bus::new(BusId(3), BusType::Pq, 230.0),
        ],
        Vec::new(),
    );
    let mut transformer = Transformer3W::new(
        [
            Winding::new(BusId(1)),
            Winding::new(BusId(2)),
            Winding::new(BusId(3)),
        ],
        [
            Impedance::new(0.0, 0.2, 100.0),
            Impedance::new(0.0, 0.3, 100.0),
            Impedance::new(0.0, 0.4, 100.0),
        ],
    );
    transformer.uid = Some("tx-main".into());
    net.transformers_3w_mut().push(transformer);

    let operators = DcOperators::build(&DcPfInstance::from_network(net).unwrap()).unwrap();

    assert_eq!(
        operators.bus_ids().len(),
        4,
        "the star bus is an analysis row"
    );
    assert_eq!(
        operators.branch_identities(),
        [
            "tx-main/winding:1",
            "tx-main/winding:2",
            "tx-main/winding:3"
        ]
    );
    assert_eq!(
        operators.analysis_sources(),
        [
            AnalysisBranchSource::ThreeWindingTransformerWinding {
                transformer_row: 0,
                winding: 0,
            },
            AnalysisBranchSource::ThreeWindingTransformerWinding {
                transformer_row: 0,
                winding: 1,
            },
            AnalysisBranchSource::ThreeWindingTransformerWinding {
                transformer_row: 0,
                winding: 2,
            },
        ]
    );
    assert_eq!(operators.calc_branch_susceptances().len(), 3);
    assert_eq!(operators.bus_power_injection().len(), 4);
    assert_eq!(
        operators
            .calc_branch_flow_dc(&[0.0, 0.01, 0.02, 0.005])
            .unwrap()
            .len(),
        3
    );
}

#[test]
fn guards_read_only_the_selected_formula() {
    // #324: a tap of 1e-200 is unread by SeriesSusceptance and ReactanceOnly,
    // so it cannot reject the branch; TapAdjustedReactance reports it.
    let mut net = case9();
    net.branches_mut()[0].tap = 1e-200;

    for formula in [
        BranchSusceptanceFormula::SeriesSusceptance,
        BranchSusceptanceFormula::ReactanceOnly,
    ] {
        let instance = DcPfInstance::from_network(net.clone())
            .unwrap()
            .with_branch_susceptance_formula(formula);
        DcOperators::build(&instance).unwrap_or_else(|error| {
            panic!("{formula:?} read an unread tap: {error}");
        });
    }
    let instance = DcPfInstance::from_network(net.clone())
        .unwrap()
        .with_branch_susceptance_formula(BranchSusceptanceFormula::TapAdjustedReactance);
    let error = DcOperators::build(&instance).unwrap_err();
    assert!(error.to_string().contains("tap"), "{error}");
}

#[test]
fn zero_impedance_refuses_and_the_merge_resolves() {
    let mut net = case9();
    let mut tie = net.branches()[0].clone();
    tie.from = BusId(5);
    tie.to = BusId(6);
    tie.r = 0.0;
    tie.x = 0.0;
    net.branches_mut().push(tie);

    let instance = DcPfInstance::from_network(net.clone()).unwrap();
    let error = DcOperators::build(&instance).unwrap_err();
    assert!(
        error.to_string().contains("merge_zero_impedance_buses"),
        "{error}"
    );

    let (merged, _, _) = merge_zero_impedance_buses(&net).unwrap();
    let merged_instance = DcPfInstance::from_network(merged).unwrap();
    DcOperators::build(&merged_instance).expect("the merged network projects");
}

#[test]
fn case118_injection_batch_reuses_the_grounded_matrix_for_1000_scenarios() {
    let network = case118();
    let original = DcPfInstance::from_network(network.clone()).unwrap();
    let mut operators = DcOperators::build(&original).unwrap();
    let baseline = operators.calc_reference_constrained_system().unwrap();
    let matrix_storage = operators
        .reference_constrained_matrix()
        .unwrap()
        .data()
        .as_ptr();
    let row_storage = operators.reference_constrained_rows().unwrap().as_ptr();
    assert_ne!(matrix_storage, baseline.matrix.data().as_ptr());

    for scenario in 1..=1_000 {
        let mut edited = network.clone();
        for load in edited.loads_mut() {
            load.p *= 1.0 + f64::from(scenario) * 1e-5;
        }
        let instance = DcPfInstance::from_network(edited).unwrap();
        operators.update(&instance).unwrap();

        let rhs = operators.calc_reference_constrained_rhs().unwrap();
        let matrix = operators.reference_constrained_matrix().unwrap();
        let rows = operators.reference_constrained_rows().unwrap();
        assert_eq!(matrix.data().as_ptr(), matrix_storage);
        assert_eq!(rows.as_ptr(), row_storage);
        assert_eq!(rows, baseline.retained_rows);
        assert_ne!(rhs, baseline.rhs);
        if scenario == 1_000 {
            let fresh = DcOperators::build(&instance)
                .unwrap()
                .calc_reference_constrained_system()
                .unwrap();
            assert_eq!(*matrix, fresh.matrix);
            assert_eq!(rows, fresh.retained_rows);
            assert_eq!(rhs, fresh.rhs);
        }
    }
}

#[test]
fn injection_updates_preserve_operator_storage() {
    let net = case9();
    let instance = DcPfInstance::from_network(net.clone()).unwrap();
    let mut operators = DcOperators::build(&instance).unwrap();
    let susceptance_before = operators.calc_branch_susceptances().as_ptr();
    let before = operators.bus_power_injection().to_vec();

    // A changed operating point: scale every load; the instance rebuilds its
    // specifications, the operators refresh injections only.
    let mut changed = net.clone();
    for load in changed.loads_mut() {
        load.p *= 1.1;
    }
    let updated = DcPfInstance::from_network(changed).unwrap();
    operators.update(&updated).unwrap();
    let after = operators.bus_power_injection().to_vec();
    assert_ne!(before, after, "the injections moved");
    assert_eq!(
        operators.calc_branch_susceptances().as_ptr(),
        susceptance_before,
        "the branch operator storage was not reconstructed"
    );
}

#[test]
fn the_grounded_rhs_subtracts_the_shift_injection() {
    // A shifted branch makes the shift term visible: with p = -B va + p_shift,
    // the grounded solve needs rhs = p - p_shift at the retained buses.
    let mut net = case9();
    net.branches_mut()[0].shift = 10.0;
    let instance = DcPfInstance::from_network(net).unwrap();
    let operators = DcOperators::build(&instance).unwrap();
    let system = operators.calc_reference_constrained_system().unwrap();

    let p = operators.bus_power_injection().to_vec();
    let branch_shift = operators.calc_branch_phase_shift_injection();
    let shift = operators.calc_bus_phase_shift_injection();
    let incidence = dense(&operators.calc_incidence_matrix());
    assert_eq!(branch_shift.len(), operators.branch_identities().len());
    assert!(branch_shift[0].abs() > 1e-9);
    assert!(branch_shift[1..].iter().all(|value| *value == 0.0));
    for row in 0..operators.bus_ids().len() {
        let expected: f64 = branch_shift
            .iter()
            .enumerate()
            .map(|(branch, value)| incidence[branch][row] * value)
            .sum();
        assert!((shift[row] - expected).abs() < 1e-12, "row {row}");
    }
    assert!(
        shift.iter().any(|value| value.abs() > 1e-9),
        "the shifted branch must inject"
    );
    for (reduced, &row) in system.retained_rows.iter().enumerate() {
        assert!(
            (system.rhs[reduced] - (p[row] - shift[row])).abs() < 1e-12,
            "row {row}"
        );
    }
    let zero_angles = vec![0.0; operators.bus_ids().len()];
    let branch_flow = operators.calc_branch_flow_dc(&zero_angles).unwrap();
    assert_eq!(branch_flow, branch_shift);
}

#[test]
fn reference_angles_couple_into_the_grounded_rhs() {
    // case118 states its reference bus (69) at Va = 30 degrees. MATPOWER's
    // dcpf.m solves Va(pvpq) = B(pvpq,pvpq) \ (Pbus(pvpq) -
    // B(pvpq,ref)*Va0(ref)); the grounded rhs here must carry that same
    // Va0(ref) term rather than solving as though the reference sat at zero.
    let net = case118();
    let reference = reference_rows_radians(&net);
    assert_eq!(reference.len(), 1, "case118 states one reference bus");
    let (ref_row, va_ref) = reference[0];
    assert!(
        (va_ref - 30_f64.to_radians()).abs() < 1e-12,
        "bus 69 states 30 degrees"
    );

    let instance = DcPfInstance::from_network(net).unwrap();
    let operators = DcOperators::build(&instance).unwrap();
    let system = operators.calc_reference_constrained_system().unwrap();

    // Independent rhs, built from the already validated public susceptance
    // matrix (untouched by this fix) rather than any internal data it
    // changes: p - p_shift - L(:, ref) * va_ref, with L = -B.
    let public_b = dense(&operators.calc_bus_susceptance_matrix());
    let p = operators.bus_power_injection().to_vec();
    let shift = operators.calc_bus_phase_shift_injection();
    for (reduced, &row) in system.retained_rows.iter().enumerate() {
        let expected = independent_grounded_rhs(&public_b, &p, &shift, &reference, row);
        assert!(
            (system.rhs[reduced] - expected).abs() < 1e-9,
            "row {row}: {} vs {expected}",
            system.rhs[reduced]
        );
    }

    // Solve the reduced system, reinstate the fixed reference angle, and
    // check the full nodal balance holds at every retained bus. Under the
    // old rhs (no coupling term) this residual is off by the reference
    // angle instead of closing.
    let solved = solve_dense(&dense(&system.matrix), &system.rhs);
    let mut va_full = vec![0.0; operators.bus_ids().len()];
    for (reduced, &row) in system.retained_rows.iter().enumerate() {
        va_full[row] = solved[reduced];
    }
    va_full[ref_row] = va_ref;
    for &row in &system.retained_rows {
        let b_va: f64 = (0..va_full.len())
            .map(|col| public_b[row][col] * va_full[col])
            .sum();
        assert!(
            (-b_va + shift[row] - p[row]).abs() < 1e-7,
            "row {row} balances with the reference angle honored"
        );
    }
}

#[test]
fn two_reference_buses_in_one_island_carry_a_nonzero_flow() {
    // Two reference buses in one island, joined through a passthrough bus
    // whose angle is unknown: both reference angles hold fixed and disagree
    // by 20 degrees, so a nonzero flow must run through the passthrough bus
    // even though it states no injection of its own. The old rhs pinned
    // every reference angle to zero, so the two references agreed and no
    // flow resulted. Nothing about this topology is exotic: MATPOWER's dcpf
    // holds both angles the same way.
    let mut bus1 = Bus::new(BusId(1), BusType::Ref, 230.0);
    bus1.va = 0.0;
    let bus2 = Bus::new(BusId(2), BusType::Pq, 230.0);
    let mut bus3 = Bus::new(BusId(3), BusType::Ref, 230.0);
    bus3.va = 20.0;

    let x = 0.1;
    let branch_12 = Branch::new(BusId(1), BusId(2), 0.0, x);
    let branch_23 = Branch::new(BusId(2), BusId(3), 0.0, x);
    let net = BalancedNetwork::in_memory(
        "two-reference-island",
        100.0,
        vec![bus1, bus2, bus3],
        vec![branch_12, branch_23],
    );

    let instance = DcPfInstance::from_network(net.clone()).unwrap();
    let operators = DcOperators::build(&instance).unwrap();
    let system = operators.calc_reference_constrained_system().unwrap();
    assert_eq!(system.retained_rows.len(), 1, "only bus 2 is retained");

    // Independent rhs, the same oracle spelling as the case118 test: p -
    // p_shift - L(:, ref) * va_ref, with L = -B from the already validated
    // public susceptance matrix, summed over both eliminated reference rows.
    let reference = reference_rows_radians(&net);
    assert_eq!(reference.len(), 2, "both bus 1 and bus 3 are reference");
    let public_b = dense(&operators.calc_bus_susceptance_matrix());
    let p = operators.bus_power_injection().to_vec();
    let shift = operators.calc_bus_phase_shift_injection();
    let retained_row = system.retained_rows[0];
    let expected_rhs = independent_grounded_rhs(&public_b, &p, &shift, &reference, retained_row);
    assert!(
        (system.rhs[0] - expected_rhs).abs() < 1e-9,
        "{} vs {expected_rhs}",
        system.rhs[0]
    );

    let solved = solve_dense(&dense(&system.matrix), &system.rhs);
    let va2 = solved[0];

    // Cross check by hand, independent of the Laplacian oracle above: equal
    // reactances split the 20 degree gap evenly, so bus 2 sits at the
    // midpoint of the two stated reference angles, and each branch carries
    // the same nonzero flow.
    let weight = 1.0 / x;
    let va1 = 0.0_f64;
    let va3 = 20_f64.to_radians();
    let expected_va2 = (weight * va1 + weight * va3) / (weight + weight);
    assert!((va2 - expected_va2).abs() < 1e-9, "{va2} vs {expected_va2}");

    let b = operators.calc_branch_susceptances();
    let flow_12 = -b[0] * (va1 - va2);
    let flow_23 = -b[1] * (va2 - va3);
    let expected_flow = -weight * (va3 - va1) / 2.0;
    assert!(
        (flow_12 - expected_flow).abs() < 1e-9,
        "{flow_12} vs {expected_flow}"
    );
    assert!(
        (flow_23 - expected_flow).abs() < 1e-9,
        "{flow_23} vs {expected_flow}"
    );
    assert!(flow_12.abs() > 1e-6, "the flow must not be zero");
}

#[test]
fn update_rejects_changed_branch_parameters() {
    let net = case9();
    let original = DcPfInstance::from_network(net.clone()).unwrap();
    let mut operators = DcOperators::build(&original).unwrap();

    let mut changed_network = net;
    changed_network.branches_mut()[0].x *= 1.1;
    let changed = DcPfInstance::from_network(changed_network).unwrap();

    let error = operators.update(&changed).unwrap_err();
    assert!(error.to_string().contains("branch parameters"), "{error}");
}

#[test]
fn a_subnormal_reactance_is_refused_like_zero() {
    // x = 1e-160 divides to a finite 1e160 weight that would annihilate every
    // real branch at its buses; the divisibility floor refuses it the same
    // way exact zero is refused.
    let mut net = case9();
    net.branches_mut()[0].r = 0.0;
    net.branches_mut()[0].x = 1e-160;
    let instance = DcPfInstance::from_network(net).unwrap();
    let error = DcOperators::build(&instance).unwrap_err();
    assert!(
        error.to_string().contains("merge_zero_impedance_buses"),
        "{error}"
    );
}

#[test]
fn update_rejects_same_size_network_with_reordered_bus_axis() {
    let net = case9();
    let original = DcPfInstance::from_network(net.clone()).unwrap();
    let mut operators = DcOperators::build(&original).unwrap();

    // Equal dimensions do not imply equal bus axes: rows must retain their BusId identity.
    let mut reordered = net;
    reordered.buses_mut().swap(0, 1);
    let changed = DcPfInstance::from_network(reordered).unwrap();

    let error = operators.update(&changed).unwrap_err();
    assert!(
        error.to_string().contains("bus IDs or bus order"),
        "{error}"
    );
}

#[test]
fn update_rejects_changed_network_base() {
    let net = case9();
    let original = DcPfInstance::from_network(net.clone()).unwrap();
    let mut operators = DcOperators::build(&original).unwrap();

    let mut changed_network = net;
    *changed_network.base_mva_mut() *= 1.1;
    let changed = DcPfInstance::from_network(changed_network).unwrap();

    let error = operators.update(&changed).unwrap_err();
    assert!(error.to_string().contains("network base"), "{error}");
}

#[test]
fn update_rejects_changed_normalization_state() {
    let net = case9();
    let original = DcPfInstance::from_network(net.clone()).unwrap();
    let mut operators = DcOperators::build(&original).unwrap();

    // Isolate the representation-state guard: preserve all electrical values
    // and flip only the metadata that changes the interpretation of phase shifts.
    let mut changed_network = net;
    *changed_network.source_format_mut() = SourceFormat::Normalized;
    let changed = DcPfInstance::from_network(changed_network).unwrap();

    let error = operators.update(&changed).unwrap_err();
    assert!(error.to_string().contains("normalization"), "{error}");
}

#[test]
fn update_rejects_changed_branch_susceptance_formula() {
    let net = case9();
    let original = DcPfInstance::from_network(net.clone()).unwrap();
    let mut operators = DcOperators::build(&original).unwrap();

    let changed = DcPfInstance::from_network(net)
        .unwrap()
        .with_branch_susceptance_formula(BranchSusceptanceFormula::ReactanceOnly);

    let error = operators.update(&changed).unwrap_err();
    assert!(error.to_string().contains("DC formula"), "{error}");
}

#[test]
fn update_rejects_changed_branch_topology() {
    let net = case9();
    let original = DcPfInstance::from_network(net.clone()).unwrap();
    let mut operators = DcOperators::build(&original).unwrap();

    let mut changed_network = net;
    // Keep matrix dimensions fixed but change which buses this branch joins.
    changed_network.branches_mut()[0].to = BusId(5);
    let changed = DcPfInstance::from_network(changed_network).unwrap();

    let error = operators.update(&changed).unwrap_err();
    assert!(error.to_string().contains("topology"), "{error}");
}

#[test]
fn update_rejects_changed_three_winding_impedance() {
    // Three-winding transformers are lowered into three analysis branches.
    // Updating one winding's impedance must invalidate operators built from
    // the prior lowered network, even though the source branch table is empty.
    let mut net = BalancedNetwork::in_memory(
        "three-winding-update",
        100.0,
        vec![
            Bus::new(BusId(1), BusType::Ref, 230.0),
            Bus::new(BusId(2), BusType::Pq, 230.0),
            Bus::new(BusId(3), BusType::Pq, 230.0),
        ],
        Vec::new(),
    );
    let mut transformer = Transformer3W::new(
        [
            Winding::new(BusId(1)),
            Winding::new(BusId(2)),
            Winding::new(BusId(3)),
        ],
        [
            Impedance::new(0.0, 0.2, 100.0),
            Impedance::new(0.0, 0.3, 100.0),
            Impedance::new(0.0, 0.4, 100.0),
        ],
    );
    transformer.uid = Some("tx-main".into());
    net.transformers_3w_mut().push(transformer);

    let original = DcPfInstance::from_network(net.clone()).unwrap();
    let mut operators = DcOperators::build(&original).unwrap();

    let mut changed = net;
    let mut transformer = Transformer3W::new(
        [
            Winding::new(BusId(1)),
            Winding::new(BusId(2)),
            Winding::new(BusId(3)),
        ],
        [
            Impedance::new(0.0, 0.25, 100.0),
            Impedance::new(0.0, 0.3, 100.0),
            Impedance::new(0.0, 0.4, 100.0),
        ],
    );
    transformer.uid = Some("tx-main".into());
    changed.transformers_3w_mut()[0] = transformer;

    let changed_instance = DcPfInstance::from_network(changed).unwrap();
    let error = operators.update(&changed_instance).unwrap_err();
    assert!(error.to_string().contains("branch parameters"), "{error}");
}

#[test]
fn update_rejects_changed_three_winding_source_row_mapping_without_mutation() {
    let buses = vec![
        Bus::new(BusId(1), BusType::Ref, 230.0),
        Bus::new(BusId(2), BusType::Pq, 230.0),
        Bus::new(BusId(3), BusType::Pq, 230.0),
    ];
    let make_transformer = |uid: &str| {
        let mut transformer = Transformer3W::new(
            [
                Winding::new(BusId(1)),
                Winding::new(BusId(2)),
                Winding::new(BusId(3)),
            ],
            [
                Impedance::new(0.0, 0.2, 100.0),
                Impedance::new(0.0, 0.3, 100.0),
                Impedance::new(0.0, 0.4, 100.0),
            ],
        );
        transformer.uid = Some(uid.into());
        transformer
    };

    let mut original_net =
        BalancedNetwork::in_memory("source-row-mapping", 100.0, buses.clone(), Vec::new());
    original_net
        .transformers_3w_mut()
        .push(make_transformer("active"));
    let original = DcPfInstance::from_network(original_net).unwrap();
    let mut operators = DcOperators::build(&original).unwrap();
    let sources_before = operators.analysis_sources().to_vec();
    let susceptances_before = operators.calc_branch_susceptances().to_vec();

    let mut changed_net =
        BalancedNetwork::in_memory("source-row-mapping", 100.0, buses, Vec::new());
    let mut offline = make_transformer("offline");
    offline.in_service = false;
    changed_net.transformers_3w_mut().push(offline);
    changed_net
        .transformers_3w_mut()
        .push(make_transformer("active"));
    let changed = DcPfInstance::from_network(changed_net).unwrap();

    let error = operators.update(&changed).unwrap_err();
    assert!(error.to_string().contains("source mappings"), "{error}");
    assert_eq!(operators.analysis_sources(), sources_before);
    assert_eq!(operators.calc_branch_susceptances(), susceptances_before);
}

#[test]
fn three_winding_tap_is_applied_once_by_the_selected_dc_formula() {
    let mut net = BalancedNetwork::in_memory(
        "tap",
        100.0,
        vec![
            Bus::new(BusId(1), BusType::Ref, 230.0),
            Bus::new(BusId(2), BusType::Pq, 230.0),
            Bus::new(BusId(3), BusType::Pq, 230.0),
        ],
        Vec::new(),
    );
    net.generators_mut()
        .push(powerio_tx::Generator::new(BusId(1)));
    let mut windings = [1, 2, 3].map(|i| Winding::new(BusId(i)));
    windings[0].tap = 1.2;
    windings[0].shift = 5.0;
    net.transformers_3w_mut().push(Transformer3W::new(
        windings,
        [Impedance::new(0.02, 0.2, 100.0); 3],
    ));
    let legacy = DcOperators::build(&DcPfInstance::from_network(net.clone()).unwrap()).unwrap();
    for f in [
        BranchSusceptanceFormula::TapAdjustedSeriesSusceptance,
        BranchSusceptanceFormula::SeriesSusceptanceNoPhaseShift,
    ] {
        let build = |net| {
            DcOperators::build(
                &DcPfInstance::from_network(net)
                    .unwrap()
                    .with_branch_susceptance_formula(f),
            )
            .unwrap()
        };
        let raw = build(net.clone());
        let normalized = build(net.to_normalized().unwrap());
        let ratio = if f.reads_tap() { 1.2 } else { 1.0 };
        assert!(
            (raw.calc_branch_susceptances()[0] * ratio - legacy.calc_branch_susceptances()[0])
                .abs()
                < 1e-12
        );
        for (a, b) in raw
            .calc_branch_susceptances()
            .iter()
            .zip(normalized.calc_branch_susceptances())
        {
            assert!((a - b).abs() < 1e-12);
        }
        for (a, b) in raw
            .calc_bus_phase_shift_injection()
            .iter()
            .zip(normalized.calc_bus_phase_shift_injection())
        {
            assert!((a - b).abs() < 1e-12);
        }
    }
}

#[test]
fn tap_adjusted_series_matches_the_unit_voltage_phase_compensated_ac_slope() {
    use num_complex::Complex64;
    for (r, x, tap, shift) in [
        (0.03, 0.1, 1.2, 0.2),
        (0.0, 0.2, 0.8, -0.1),
        (0.1, 0.1, 1.0, 0.0),
    ] {
        let y = Complex64::new(r, x).inv();
        let t = Complex64::from_polar(tap, shift);
        let power = |delta| {
            let vf = Complex64::from_polar(1.0, delta);
            let current = (y + Complex64::new(0.0, 0.01)) / t.norm_sqr() * vf - y / t.conj();
            (vf * current.conj()).re
        };
        let eps = 1e-6;
        // Unit voltage, with theta_from - theta_to = shift, not equal bus
        // angles. At other angles the derivative also reads g and the angle.
        let derivative = (power(shift + eps) - power(shift - eps)) / (2.0 * eps);
        let coefficient = BranchSusceptanceFormula::TapAdjustedSeriesSusceptance
            .calc_solver_edge_weight(r, x, tap);
        assert!((derivative - coefficient).abs() < 1e-7);
    }
}

#[test]
fn source_zero_tap_is_unity_for_every_dc_variant() {
    let mut network = BalancedNetwork::in_memory(
        "zero tap",
        100.0,
        vec![
            Bus::new(BusId(1), BusType::Ref, 230.0),
            Bus::new(BusId(2), BusType::Pq, 230.0),
        ],
        vec![Branch::new(BusId(1), BusId(2), 0.03, 0.1)],
    );
    network
        .generators_mut()
        .push(powerio_tx::Generator::new(BusId(1)));
    network.branches_mut()[0].shift = 5.0;
    for formula in [
        BranchSusceptanceFormula::SeriesSusceptance,
        BranchSusceptanceFormula::SeriesSusceptanceNoPhaseShift,
        BranchSusceptanceFormula::TapAdjustedReactance,
        BranchSusceptanceFormula::TapAdjustedSeriesSusceptance,
        BranchSusceptanceFormula::ReactanceOnly,
    ] {
        let mut build = |tap| {
            network.branches_mut()[0].tap = tap;
            DcOperators::build(
                &DcPfInstance::from_network(network.clone())
                    .unwrap()
                    .with_branch_susceptance_formula(formula),
            )
            .unwrap()
        };
        let zero = build(0.0);
        let unity = build(1.0);
        for (a, b) in zero
            .calc_branch_susceptances()
            .iter()
            .zip(unity.calc_branch_susceptances())
        {
            assert!((a - b).abs() < 1e-12);
        }
        for (a, b) in zero
            .calc_bus_phase_shift_injection()
            .iter()
            .zip(unity.calc_bus_phase_shift_injection())
        {
            assert!((a - b).abs() < 1e-12);
        }
    }
}

#[test]
fn tap_adjusted_models_preserve_the_network_under_transformer_reversal() {
    let mut net = BalancedNetwork::in_memory(
        "reversal",
        100.0,
        vec![
            Bus::new(BusId(1), BusType::Ref, 230.0),
            Bus::new(BusId(2), BusType::Pq, 230.0),
            Bus::new(BusId(3), BusType::Pq, 230.0),
        ],
        vec![
            Branch::new(BusId(1), BusId(2), 0.03, 0.1),
            Branch::new(BusId(2), BusId(3), 0.02, 0.2),
            Branch::new(BusId(3), BusId(1), 0.01, 0.15),
        ],
    );
    net.generators_mut()
        .push(powerio_tx::Generator::new(BusId(1)));
    let branch = &mut net.branches_mut()[0];
    branch.tap = 1.2;
    branch.shift = 7.0;
    branch.angmin = -25.0;
    branch.angmax = 40.0;
    let mut reversed = net.clone();
    let branch = &mut reversed.branches_mut()[0];
    // PowerModels correct_branch_directions!: move the impedance reference
    // side as well as swapping endpoints. There are no shunts in this fixture.
    std::mem::swap(&mut branch.from, &mut branch.to);
    branch.r *= branch.tap.powi(2);
    branch.x *= branch.tap.powi(2);
    branch.tap = 1.0 / branch.tap;
    branch.shift = -branch.shift;
    (branch.angmin, branch.angmax) = (-branch.angmax, -branch.angmin);
    for formula in [
        BranchSusceptanceFormula::TapAdjustedReactance,
        BranchSusceptanceFormula::TapAdjustedSeriesSusceptance,
    ] {
        let build = |net| {
            DcOperators::build(
                &DcPfInstance::from_network(net)
                    .unwrap()
                    .with_branch_susceptance_formula(formula),
            )
            .unwrap()
        };
        let original = build(net.clone());
        let matrix = dense(&original.calc_bus_susceptance_matrix());
        let solve = |op: &DcOperators| {
            let system = op.calc_reference_constrained_system().unwrap();
            let solution = solve_dense(&dense(&system.matrix), &system.rhs);
            let mut angles = vec![0.0; 3];
            for (row, value) in system.retained_rows.iter().zip(solution) {
                angles[*row] = value;
            }
            angles
        };
        let angles = solve(&original);
        let flows = original.calc_branch_flow_dc(&angles).unwrap();
        assert!(flows[0].abs() > 1e-3, "phase shift must drive a loop flow");
        for candidate in [reversed.clone(), reversed.to_normalized().unwrap()] {
            let op = build(candidate);
            for (a, b) in matrix.iter().zip(dense(&op.calc_bus_susceptance_matrix())) {
                assert_reversal_close(a, &b);
            }
            assert_reversal_close(
                &original.calc_bus_phase_shift_injection(),
                &op.calc_bus_phase_shift_injection(),
            );
            let reversed_angles = solve(&op);
            assert_reversal_close(&angles, &reversed_angles);
            assert_reversal_close(
                &[-flows[0], flows[1], flows[2]],
                &op.calc_branch_flow_dc(&reversed_angles).unwrap(),
            );
            let angle_difference = angles[0] - angles[1];
            let a = &net.branches()[0];
            let b = &reversed.branches()[0];
            assert_reversal_close(
                &[
                    angle_difference - a.angmin.to_radians(),
                    a.angmax.to_radians() - angle_difference,
                ],
                &[
                    b.angmax.to_radians() + angle_difference,
                    -angle_difference - b.angmin.to_radians(),
                ],
            );
        }
        let normalized = build(net.to_normalized().unwrap());
        assert_reversal_close(&angles, &solve(&normalized));
        assert_reversal_close(&flows, &normalized.calc_branch_flow_dc(&angles).unwrap());
    }
    for formula in [
        BranchSusceptanceFormula::SeriesSusceptance,
        BranchSusceptanceFormula::SeriesSusceptanceNoPhaseShift,
        BranchSusceptanceFormula::ReactanceOnly,
    ] {
        let a = &net.branches()[0];
        let b = &reversed.branches()[0];
        let weight = |b: &Branch| formula.calc_solver_edge_weight(b.r, b.x, b.tap);
        assert_reversal_close(&[weight(b)], &[weight(a) / a.tap.powi(2)]);
    }
}

fn assert_reversal_close(a: &[f64], b: &[f64]) {
    assert_eq!(a.len(), b.len());
    for (a, b) in a.iter().zip(b) {
        assert!((a - b).abs() < 1e-11, "{a} != {b}");
    }
}

#[test]
fn normalized_boundary_conditions_give_the_same_dc_system() {
    use powerio_prob::{AcBusSpecification, AcPfInstance, DcBusSpecification};
    for name in ["case9.m", "t_case9_dcline.m"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../tests/data")
            .join(name);
        let mut raw = powerio_tx::parse(Source::open(path).unwrap())
            .unwrap()
            .into_value();
        // Normalization filters offline rows. A comparison on a shared
        // axis includes the energized HVDC terminals.
        raw.buses_mut()[0].va = 30.0;
        for base in [1.0, 50.0, 100.0] {
            *raw.base_mva_mut() = base;
            let normalized = raw.to_normalized().unwrap();
            let expected =
                DcOperators::build(&DcPfInstance::from_network(raw.clone()).unwrap()).unwrap();
            let direct = DcPfInstance::from_network(normalized.clone()).unwrap();
            let ac = AcPfInstance::from_network(normalized.clone()).unwrap();
            let projected = ac.to_dc_pf().0;
            for dc in [direct, projected] {
                let ops = DcOperators::build(&dc).unwrap();
                assert_eq!(ops.bus_ids(), expected.bus_ids());
                for (a, b) in ops
                    .bus_power_injection()
                    .iter()
                    .zip(expected.bus_power_injection())
                {
                    assert!((a - b).abs() < 1e-11, "{name} base {base}: {a} versus {b}");
                }
                let got = ops.calc_reference_constrained_system().unwrap();
                let want = expected.calc_reference_constrained_system().unwrap();
                assert_eq!(got.retained_rows, want.retained_rows);
                for (a, b) in got.rhs.iter().zip(want.rhs) {
                    assert!((a - b).abs() < 1e-11, "{name} base {base}: {a} versus {b}");
                }
            }
            let mut specs = ac.specifications().to_vec();
            specs[0] = AcBusSpecification::Reference { vm: 1.0, va: 0.5 };
            specs[4] = AcBusSpecification::Pq { p: -0.1, q: 0.02 };
            let custom = AcPfInstance::new(normalized, specs).unwrap();
            let dc = custom.to_dc_pf().0;
            let DcBusSpecification::Reference { va_degrees } = dc.specifications()[0] else {
                panic!("reference")
            };
            let DcBusSpecification::NetActivePower { p_mw } = dc.specifications()[4] else {
                panic!("load")
            };
            assert!((va_degrees - 0.5_f64.to_degrees()).abs() < 1e-12);
            assert!((p_mw + 0.1 * base).abs() < 1e-12);
        }
    }
}

#[test]
fn scenario_refresh_matches_independent_dc_solves() {
    fn solve(ops: &DcOperators, net: &BalancedNetwork) -> (Vec<f64>, Vec<f64>) {
        let system = ops.calc_reference_constrained_system().unwrap();
        let reduced = solve_dense(&dense(&system.matrix), &system.rhs);
        let mut angles = vec![0.0; ops.bus_ids().len()];
        for (row, va) in reference_rows_radians(net) {
            angles[row] = va;
        }
        for (row, va) in system.retained_rows.into_iter().zip(reduced) {
            angles[row] = va;
        }
        let flows = ops.calc_branch_flow_dc(&angles).unwrap();
        (angles, flows)
    }

    let mut net = case9();
    net.branches_mut()[0].shift = 3.0;
    let base = DcPfInstance::from_network(net.clone()).unwrap();
    let mut ops = DcOperators::build(&base).unwrap();
    let storage = ops.calc_branch_susceptances().as_ptr();
    for k in 0..1000 {
        let mut edited = net.clone();
        match k {
            0 => edited.branches_mut()[0].rate_a = 123.0,
            1 => edited.generators_mut()[1].pg += 9.0,
            _ => edited.loads_mut()[0].p += f64::from(k) / 100.0,
        }
        let next = DcPfInstance::from_network(edited).unwrap();
        ops.update(&next).unwrap();
        assert_eq!(storage, ops.calc_branch_susceptances().as_ptr());
        let fresh = DcOperators::build(&next).unwrap();
        assert_eq!(ops.branch_identities(), fresh.branch_identities());
        let (angles, flows) = solve(&ops, next.network());
        let (expected, expected_flows) = solve(&fresh, next.network());
        for (got, want) in angles
            .iter()
            .chain(&flows)
            .zip(expected.iter().chain(&expected_flows))
        {
            assert!((got - want).abs() < 1e-9, "scenario {k}");
        }
    }
    let before = ops.calc_reference_constrained_system().unwrap();
    net.branches_mut()[1].in_service = false;
    ops.update(&DcPfInstance::from_network(net).unwrap())
        .unwrap_err();
    assert_eq!(ops.calc_reference_constrained_rhs().unwrap(), before.rhs);
    assert_eq!(ops.reference_constrained_matrix().unwrap(), &before.matrix);
    assert_eq!(ops.calc_reference_constrained_system().unwrap(), before);
}

#[test]
fn changing_reference_angles_or_rows_refreshes_grounding() {
    let mut net = case9();
    let mut ops = DcOperators::build(&DcPfInstance::from_network(net.clone()).unwrap()).unwrap();
    let initial_rows = ops.reference_constrained_rows().unwrap().to_vec();
    for (first, second, angle) in [
        (BusType::Ref, BusType::Pv, 0.0),
        (BusType::Ref, BusType::Pv, 10.0),
        (BusType::Ref, BusType::Ref, 10.0),
        (BusType::Ref, BusType::Pv, 0.0),
        (BusType::Pv, BusType::Ref, 0.0),
    ] {
        net.buses_mut()[0].kind = first;
        net.buses_mut()[0].va = angle;
        net.buses_mut()[1].kind = second;
        net.buses_mut()[1].va = 0.0;
        let instance = DcPfInstance::from_network(net.clone()).unwrap();
        ops.update(&instance).unwrap();
        let fresh = DcOperators::build(&instance)
            .unwrap()
            .calc_reference_constrained_system()
            .unwrap();
        assert_eq!(
            ops.reference_constrained_rows().unwrap(),
            fresh.retained_rows
        );
        assert_eq!(ops.reference_constrained_matrix().unwrap(), &fresh.matrix);
        assert_eq!(ops.calc_reference_constrained_rhs().unwrap(), fresh.rhs);
        assert_eq!(ops.calc_reference_constrained_system().unwrap(), fresh);
    }
    let swapped_rows = ops.reference_constrained_rows().unwrap();
    assert_eq!(swapped_rows.len(), initial_rows.len());
    assert_ne!(swapped_rows, initial_rows);
}

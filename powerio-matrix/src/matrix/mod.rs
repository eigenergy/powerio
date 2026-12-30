//! Sparse matrix calculations for power system cases.
//!
//! DC OPF and sensitivity builders use the DC bus susceptance matrix
//! `L = A diag(b) Aᵀ`, where `A` is the signed bus by branch incidence matrix
//! (n×m) and `b` is the positive branch susceptance vector. Stored nonzero off
//! diagonal entries are negative, diagonals are nonnegative, and
//! `diag = sum of |off-diagonal|`; this is the M-matrix form SDDM solvers expect
//! once the grounded matrix is positive definite.

mod adjacency;
mod bdoubleprime;
mod bprime;
mod incidence;
mod lacpf;
pub mod laplacian;
pub mod multiconductor;
pub mod sensitivity;
pub mod triplet;
mod ybus;

#[cfg(test)]
mod tests;

pub use adjacency::calc_adjacency_matrix;
pub use bdoubleprime::calc_bdoubleprime_matrix;
pub use bprime::calc_bprime_matrix;
pub(crate) use incidence::{
    IncidenceParts, assemble_bus_branch_incidence, assemble_bus_indicator, build_incidence,
    calc_bus_scatter, calc_dc_angle_difference, calc_dc_branch_flow, calc_dc_branch_flow_into,
    calc_dc_flow_offset, calc_dc_flow_weight_derivative, calc_dc_phase_shift_withdrawal,
};
pub use incidence::{calc_diagonal, calc_solver_branch_flow_matrix, calc_susceptance_diagonal};
pub use lacpf::calc_lacpf_matrix;
pub(crate) use laplacian::ground_with;
pub use laplacian::{
    GroundedIndexMap, Grounding, calc_reference_indicator, calc_unit_vector,
    calc_weighted_laplacian, ground_at, ground_at_each,
};
pub use powerio_tx::BranchSusceptanceFormula;
pub use sensitivity::{
    GroundedLaplacianFactor, IslandPtdf, SensitivityMatrices, SensitivityMatrixMetadata,
    SensitivityMetadata, SensitivityOptions, SensitivitySolver, SensitivitySolverPath,
    calc_edge_flows, calc_edge_laplacian_product, calc_lodf, calc_lodf_columns, calc_ptdf,
    calc_ptdf_by_island, calc_ptdf_columns, calc_ptdf_lodf, calc_ptdf_lodf_with_options,
    calc_ptdf_rows,
};
pub use ybus::{YbusParts, calc_admittance_matrix};
// Crate-internal: the gridfm columnar export and the stated-state balance reuse
// the per-branch admittance and flow kernels so their branch powers and Y_bus
// agree with `calc_admittance_matrix` by construction.
pub(crate) use ybus::{
    AdmittanceInputs, AdmittanceStamp, YbusFlags, admittance_row, branch_admittance,
    branch_flow_partials, branch_flows,
};

use sprs::CsMat;

/// The product `a x` of a CSR matrix and a dense vector, each row summed in
/// its stored column order. The one sparse matrix-vector product the crate's
/// builders share.
pub(crate) fn calc_csr_product(a: &CsMat<f64>, x: &[f64]) -> Vec<f64> {
    a.outer_iterator()
        .map(|row| row.iter().map(|(j, &v)| v * x[j]).sum())
        .collect()
}

/// Which MATPOWER fast decoupled scheme to use.
///
/// - `Bx`: clears resistance for `Bpp`.
/// - `Xb`: clears resistance for `Bp`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum Scheme {
    #[default]
    Bx,
    Xb,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BuildOptions {
    pub scheme: Scheme,
    /// Apply tap ratios when building Y_bus. MATPOWER `Bp` sets tap magnitudes
    /// to one and `Bpp` keeps them.
    pub include_taps: bool,
    /// Apply phase shifts when building Y_bus. MATPOWER `Bp` keeps phase
    /// shifts and `Bpp` clears them.
    pub include_shifts: bool,
    /// Drop branches whose `r² + x² = 0` (true) or error out (false).
    pub skip_zero_impedance: bool,
}

impl Default for BuildOptions {
    fn default() -> Self {
        Self {
            scheme: Scheme::Bx,
            include_taps: true,
            include_shifts: true,
            // Zero impedance branches are preserved in networks and
            // instances, so a builder refuses one until the caller resolves
            // it explicitly (merge_zero_impedance_buses) or opts into
            // skipping, matching DcOpfAssemblyOptions::skip_zero_impedance's
            // own default in the dcopf module.
            skip_zero_impedance: false,
        }
    }
}

/// Which branch denominator a matrix builder uses when deciding whether a branch
/// can contribute a finite admittance or susceptance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum ZeroImpedanceRule {
    /// Full series impedance, `r² + x²`. Used by Y_bus, LACPF, Bp in BX mode,
    /// and Bpp in XB mode.
    Series,
    /// Reactance only denominator, `x`. Used by DC incidence, Bp in XB mode,
    /// and Bpp in BX mode after resistance is zeroed.
    Reactance,
}

/// Branch rows skipped because the selected builder cannot represent a zero
/// branch denominator.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub struct ZeroImpedanceSkips {
    pub count: usize,
    pub branch_indices: Vec<usize>,
}

impl ZeroImpedanceSkips {
    pub fn new(branch_indices: Vec<usize>) -> Self {
        Self {
            count: branch_indices.len(),
            branch_indices,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

/// Count in-service branch rows the given builder rule will skip. This is the
/// shared accounting used by matrix metadata and solver property regressions.
pub fn calc_zero_impedance_skips(
    case: &crate::indexed::IndexedNetwork,
    rule: ZeroImpedanceRule,
) -> ZeroImpedanceSkips {
    let branch_indices = case
        .in_service_branches()
        .filter_map(|(row, br)| {
            let zero = match rule {
                ZeroImpedanceRule::Series => br.r * br.r + br.x * br.x == 0.0,
                ZeroImpedanceRule::Reactance => br.x == 0.0,
            };
            zero.then_some(row)
        })
        .collect();
    ZeroImpedanceSkips::new(branch_indices)
}

/// Common stats over a sparse matrix used by the TUI and `meta.json`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub struct MatrixStats {
    pub n: usize,
    pub nnz: usize,
    pub min_diag: f64,
    pub max_diag: f64,
    /// Smallest `D_ii - sum_j |O_ij|` across all rows. Negative means
    /// the matrix is not diagonally dominant.
    pub min_dd_margin: f64,
    /// Whether all off-diagonals are ≤ 0 (M-matrix sign pattern).
    pub m_matrix_sign: bool,
    pub frobenius_norm: f64,
    /// Branch rows skipped under `BuildOptions::skip_zero_impedance`.
    #[serde(default)]
    pub skipped_zero_impedance: usize,
    /// Source branch row indices skipped under `BuildOptions::skip_zero_impedance`.
    #[serde(default)]
    pub skipped_zero_impedance_branches: Vec<usize>,
}

impl MatrixStats {
    pub fn from_csr(a: &CsMat<f64>) -> Self {
        let n = a.rows();
        let mut min_diag = f64::INFINITY;
        let mut max_diag = f64::NEG_INFINITY;
        let mut min_dd = f64::INFINITY;
        let mut m_sign = true;
        let mut fro_sq = 0.0_f64;

        for (row_idx, row) in a.outer_iterator().enumerate() {
            let mut diag = 0.0_f64;
            let mut off_abs = 0.0_f64;
            for (col, &v) in row.iter() {
                fro_sq += v * v;
                if col == row_idx {
                    diag = v;
                } else {
                    off_abs += v.abs();
                    if v > 0.0 {
                        m_sign = false;
                    }
                }
            }
            min_diag = min_diag.min(diag);
            max_diag = max_diag.max(diag);
            min_dd = min_dd.min(diag - off_abs);
        }

        Self {
            n,
            nnz: a.nnz(),
            min_diag,
            max_diag,
            min_dd_margin: min_dd,
            m_matrix_sign: m_sign,
            frobenius_norm: fro_sq.sqrt(),
            skipped_zero_impedance: 0,
            skipped_zero_impedance_branches: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_zero_impedance_skips(mut self, skips: ZeroImpedanceSkips) -> Self {
        self.skipped_zero_impedance = skips.count;
        self.skipped_zero_impedance_branches = skips.branch_indices;
        self
    }
}

/// Negate every stored value of a sparse matrix in place. Used where the input
/// is owned and consumed straight away (B″ and the `YbusB` pipeline arm), so no
/// clone of the structure is needed.
pub(crate) fn negate_into(mut a: CsMat<f64>) -> CsMat<f64> {
    a.data_mut().iter_mut().for_each(|v| *v = -*v);
    a
}

/// Whether a matrix is SDDM (symmetric diagonally dominant M-matrix).
/// Useful as a quick sanity check before feeding it to an SDDM solver.
pub fn check_sddm(a: &CsMat<f64>) -> bool {
    // IEEE comparisons with NaN are false, including the symmetry and
    // diagonal-dominance checks below. Reject non-finite stored values before
    // relying on those comparisons; otherwise an invalid matrix can pass as
    // SDDM and reach a solver.
    if !a.data().iter().all(|value| value.is_finite()) || !is_symmetric(a) {
        return false;
    }
    let stats = MatrixStats::from_csr(a);
    stats.m_matrix_sign && stats.min_dd_margin >= -1e-12 && stats.min_diag > 0.0
}

fn is_symmetric(a: &CsMat<f64>) -> bool {
    if a.rows() != a.cols() {
        return false;
    }
    for (&v, (i, j)) in a {
        let other = a.get(j, i).copied().unwrap_or(0.0);
        let scale = v.abs().max(other.abs()).max(1.0);
        if (v - other).abs() > 1e-12 * scale {
            return false;
        }
    }
    true
}

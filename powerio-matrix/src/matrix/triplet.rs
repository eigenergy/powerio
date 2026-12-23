//! `CooBuilder` — a small HashMap backed coordinate format accumulator.
//! Deduplicates `(i, j)` entries on insert (each `add` is O(1) amortized,
//! independent of `nnz`). Replaces the previous Vec linear scan
//! accumulator, which was O(nnz²) per case.
//!
//! Square by default (`new`), rectangular via `new_rect` for incidence,
//! branch flow, and generator→bus matrices.

use rustc_hash::{FxBuildHasher, FxHashMap};
use sprs::{CsMat, TriMat};

type CoordinateMap = FxHashMap<u64, f64>;

#[derive(Debug, Clone)]
pub struct CooBuilder {
    rows: usize,
    cols: usize,
    entries: CoordinateMap,
}

impl CooBuilder {
    /// Square `n × n` accumulator.
    pub fn new(n: usize) -> Self {
        Self::new_rect(n, n)
    }

    /// Square `n × n` accumulator with a pre-sized entry table.
    pub fn with_capacity(n: usize, capacity: usize) -> Self {
        Self::with_capacity_rect(n, n, capacity)
    }

    /// Rectangular `rows × cols` accumulator.
    pub fn new_rect(rows: usize, cols: usize) -> Self {
        Self {
            rows,
            cols,
            entries: CoordinateMap::default(),
        }
    }

    /// Rectangular `rows × cols` accumulator with a pre-sized entry table.
    pub fn with_capacity_rect(rows: usize, cols: usize, capacity: usize) -> Self {
        Self {
            rows,
            cols,
            entries: CoordinateMap::with_capacity_and_hasher(capacity, FxBuildHasher),
        }
    }

    /// Side length for a square builder (row count in general).
    #[inline]
    pub fn n(&self) -> usize {
        self.rows
    }

    /// `(rows, cols)`.
    #[inline]
    pub fn shape(&self) -> (usize, usize) {
        (self.rows, self.cols)
    }

    /// Accumulate `v` into entry `(i, j)`. Skips the insert if `v == 0.0`.
    ///
    /// # Panics
    /// Panics if `(i, j)` is outside the matrix shape or the packed coordinate
    /// key overflows `u64`.
    #[inline]
    pub fn add(&mut self, i: usize, j: usize, v: f64) {
        if v == 0.0 {
            return;
        }
        assert!(
            i < self.rows && j < self.cols,
            "COO coordinate ({i}, {j}) out of bounds for shape {}x{}",
            self.rows,
            self.cols
        );
        let key = (i as u64)
            .checked_mul(self.cols as u64)
            .and_then(|base| base.checked_add(j as u64))
            .expect("COO matrix dimensions overflow u64");
        *self.entries.entry(key).or_insert(0.0) += v;
    }

    /// Symmetrically accumulate `v` into both `(i, j)` and `(j, i)`. Square
    /// builders only.
    #[inline]
    pub fn add_sym(&mut self, i: usize, j: usize, v: f64) {
        if i == j {
            self.add(i, j, v);
        } else {
            self.add(i, j, v);
            self.add(j, i, v);
        }
    }

    /// Finish as a `CsMat<f64>` (CSR) with explicit zeros pruned.
    pub fn finish_csr(self) -> CsMat<f64> {
        let mut tri = TriMat::with_capacity((self.rows, self.cols), self.entries.len());
        let cols = self.cols as u64;
        for (key, v) in self.entries {
            if v != 0.0 {
                let i = (key / cols) as usize;
                let j = (key % cols) as usize;
                tri.add_triplet(i, j, v);
            }
        }
        tri.to_csr()
    }

    /// Finish as CSR with explicit zeros pruned off the diagonal, and an
    /// entry at every diagonal position of the leading square, an explicit
    /// zero where nothing accumulated.
    pub(crate) fn finish_csr_with_diagonal(self) -> CsMat<f64> {
        let side = self.rows.min(self.cols);
        let mut tri = TriMat::with_capacity((self.rows, self.cols), self.entries.len() + side);
        let mut has_diagonal = vec![false; side];
        let cols = self.cols as u64;
        for (key, v) in self.entries {
            let i = (key / cols) as usize;
            let j = (key % cols) as usize;
            if i == j {
                has_diagonal[i] = true;
                tri.add_triplet(i, j, v);
            } else if v != 0.0 {
                tri.add_triplet(i, j, v);
            }
        }
        for (k, _) in has_diagonal
            .iter()
            .enumerate()
            .filter(|(_, present)| !**present)
        {
            tri.add_triplet(k, k, 0.0);
        }
        tri.to_csr()
    }

    /// Finish as a CSC matrix.
    pub fn finish_csc(self) -> CsMat<f64> {
        self.finish_csr().to_csc()
    }
}

#[cfg(test)]
mod tests {
    use super::CooBuilder;

    #[test]
    fn large_square_dimensions_exceeding_u32_product_roundtrip() {
        // 82_000 * 82_000 = 6_724_000_000 > u32::MAX; must not overflow on 32-bit targets (wasm32).
        let n = 82_000;
        let mut coo = CooBuilder::with_capacity(n, 8);
        coo.add(0, 0, 1.0);
        coo.add(0, n - 1, -1.0);
        coo.add(n - 1, n - 1, 4.0);
        coo.add(n - 1, n - 1, 2.5);
        coo.add_sym(65_536, n - 1, -3.25);

        let csr = coo.clone().finish_csr();
        assert_eq!(csr.shape(), (n, n));
        assert_eq!(csr.get(0, 0).copied(), Some(1.0));
        assert_eq!(csr.get(0, n - 1).copied(), Some(-1.0));
        assert_eq!(csr.get(n - 1, n - 1).copied(), Some(6.5));
        assert_eq!(csr.get(65_536, n - 1).copied(), Some(-3.25));
        assert_eq!(csr.get(n - 1, 65_536).copied(), Some(-3.25));

        let csc = coo.finish_csc();
        assert_eq!(csc.shape(), (n, n));
        assert_eq!(csc.get(n - 1, 65_536).copied(), Some(-3.25));
    }

    #[test]
    fn large_dimensions_finish_csr_with_diagonal() {
        let n = 70_000;
        let mut coo = CooBuilder::with_capacity(n, 4);
        coo.add(n - 1, n - 2, -2.0);
        coo.add(n - 1, n - 1, 5.0);

        let csr = coo.finish_csr_with_diagonal();
        assert_eq!(csr.shape(), (n, n));
        assert_eq!(csr.get(0, 0).copied(), Some(0.0));
        assert_eq!(csr.get(n - 1, n - 2).copied(), Some(-2.0));
        assert_eq!(csr.get(n - 1, n - 1).copied(), Some(5.0));
    }

    #[test]
    fn large_rectangular_dimensions_exceeding_u32_product() {
        let mut coo = CooBuilder::new_rect(70_000, 80_000);
        coo.add(69_999, 79_999, -3.5);
        let csr = coo.finish_csr();
        assert_eq!(csr.shape(), (70_000, 80_000));
        assert_eq!(csr.get(69_999, 79_999).copied(), Some(-3.5));
    }
}

//! These signatures must compile with the consumer's dependency versions.

use arrow::record_batch::RecordBatch;
use num_complex::Complex64;
use powerio_matrix::{GridfmTables, matrix::calc_diagonal};
use powerio_tx::PiModel;
use sprs::CsMat;

pub fn diagonal(values: &[f64]) -> CsMat<f64> {
    calc_diagonal(values)
}

pub fn admittance(series: Complex64) -> [Complex64; 4] {
    PiModel::new(series, Complex64::default(), Complex64::default(), 1.0, 0.0).calc_block()
}

pub fn bus_batch(tables: &GridfmTables) -> &RecordBatch {
    &tables.bus
}

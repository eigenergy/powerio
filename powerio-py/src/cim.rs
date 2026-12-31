//! Read-only access to CGMES statements before electrical conversion.
use std::path::PathBuf;

use powerio_core::{Destination, Source};
use pyo3::prelude::*;

use super::{core_error_pyerr, core_open_pyerr, core_pyerr};

/// Immutable CIM XML profiles joined by RDF identifier, retaining source
/// statements before the conversion to a balanced network.
#[pyclass(name = "CimProfiles", module = "powerio", frozen)]
pub(crate) struct PyCimProfiles(powerio_tx::format::CimProfiles);

#[pymethods]
impl PyCimProfiles {
    /// Load the XML profiles in a directory, without retaining input files.
    #[staticmethod]
    fn read(py: Python<'_>, directory: PathBuf) -> PyResult<Self> {
        py.detach(|| {
            let source = Source::open(&directory).map_err(|e| core_open_pyerr(&directory, &e))?;
            powerio_tx::format::CimProfiles::read(source)
                .map(Self)
                .map_err(core_pyerr)
        })
    }

    fn __len__(&self) -> usize {
        self.0.len()
    }

    /// Number of subjects explicitly described by this class.
    fn count_type(&self, name: &str) -> usize {
        self.0.count_type(name)
    }

    /// Number of distinct subjects with a property, including subclasses.
    fn count_property(&self, name: &str) -> usize {
        self.0.count_property(name)
    }

    /// Normalized identifiers of subjects of this class in input order.
    fn ids(&self, name: &str) -> Vec<&str> {
        self.0.ids(name)
    }

    /// Literal or resource values for a normalized ID across all profiles.
    fn values(&self, identifier: &str, property: &str) -> Vec<&str> {
        self.0.values(identifier, property)
    }

    /// Write fresh XML from the loaded statements to a new directory.
    fn write(&self, py: Python<'_>, directory: PathBuf) -> PyResult<()> {
        py.detach(|| {
            self.0
                .emit(Destination::path(directory))
                .map(|_| ())
                .map_err(|e| core_error_pyerr(&e))
        })
    }
}

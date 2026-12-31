//! PyO3 extension behind the `powerio` Python package.
//!
//! The extension exposes parsing, emission, serialization, transformations,
//! matrices, modules, and calculation values. Base operations do not import
//! NumPy or SciPy.
//!
//! The matrix methods hand back COO triplets as plain Python lists
//! (`data`, `row`, `col`, `shape`); there is no NumPy at this layer. The
//! Python `powerio` package assembles those into `scipy.sparse` matrices and
//! NetworkX graphs when the corresponding extra is installed.
//!
//! Indices narrow to `i32` to match SciPy's default index width.
//! `coo_triplets` checks the bound before conversion.

mod cim;
mod collection;

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList, PyTuple};
use sprs::CsMat;

// Keep the many short-lived parser allocations in the extension's own heap.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

use powerio::{BalancedNetwork, BranchSusceptanceFormula};
use powerio_matrix::matrix::{
    BuildOptions, Scheme, SensitivityOptions, SensitivitySolver, calc_adjacency_matrix,
    calc_admittance_matrix, calc_bdoubleprime_matrix, calc_bprime_matrix, calc_lacpf_matrix,
    calc_ptdf_lodf_with_options,
};
use powerio_matrix::{DcOperatorOptions, DcOperators};
use powerio_tx::{
    Detection, IndexCore, IndexedNetwork, JsonClass, NormalizeOptions,
    POWER_MODELS_ANGLE_BOUND_PAD, classify_json_text as classify_balanced_json_text,
};

/// Diagnostic codes this binding raises on its own, beside the codes the core
/// crates report.
pub mod codes {
    powerio_core::diagnostic_codes! {
        BIND_PY_PANIC = "BIND.PY.PANIC", Error,
            "a panic was caught at the Python boundary and did not cross it", category = Data;
        BIND_PY_SIMAUTO = "BIND.PY.SIMAUTO", Error,
            "PowerWorld Simulator's SimAuto server is absent or refused a step of a .pwb write", category = Output;
    }
}

pyo3::create_exception!(
    powerio,
    PowerIOError,
    pyo3::exceptions::PyValueError,
    "Base error raised by the powerio parser, emitter, or matrix calculations.\n\n\
     Subclasses `ValueError`: every failure it covers is a statement about a \
     value the caller supplied. I/O failures do not reach it; they raise the \
     matching `OSError` subclass by value. Failures mapped from the Rust core \
     carry the diagnostic code string as a `.code` attribute."
);

pyo3::create_exception!(
    powerio,
    PowerIOParseError,
    PowerIOError,
    "A case file is malformed or unparseable (missing/short rows, bad numbers, \
     unbalanced brackets, format read failures)."
);

pyo3::create_exception!(
    powerio,
    PowerIODataError,
    PowerIOError,
    "A well-formed case cannot satisfy a requested operation (no generators, \
     wrong reference bus count, an unknown bus reference, zero/non-finite \
     branch impedance, a disconnected or singular network, a scenario batch \
     shape mismatch, or a dimension/cost mismatch)."
);

/// Map a PowerIO error onto the right Python exception, driven by
/// [`Error::category`]. I/O failures become the matching `OSError` subclass
/// (`FileNotFoundError`, `PermissionError`, …); an unknown/uninferable format
/// becomes a `ValueError`; malformed input becomes [`PowerIOParseError`] and an
/// unmet operation precondition becomes [`PowerIODataError`]. Both subclass
/// [`PowerIOError`], so existing `except PowerIOError` handlers keep working;
/// output-side write failures fall back to the [`PowerIOError`] base.
/// Map a classified powerio failure onto the Python exception hierarchy.
///
/// Every crate's error carries the same `category()`, so one mapping serves
/// all of them and the hierarchy cannot drift per surface.
fn categorized_pyerr(
    category: powerio_tx::ErrorCategory,
    code: &'static str,
    msg: String,
) -> PyErr {
    use powerio_tx::ErrorCategory as C;
    let err = match category {
        // A request refusal is a PowerIOError, never a bare ValueError, the
        // same rule core_error_pyerr states; PowerIOError subclasses
        // ValueError so existing except clauses keep matching.
        C::Request => PowerIOError::new_err(msg),
        C::Parse => PowerIOParseError::new_err(msg),
        C::Data => PowerIODataError::new_err(msg),
        // `Io` is unwrapped by the callers below when it still carries the
        // original `std::io::Error`; `Output` (mtx/parquet) maps to the base.
        C::Io | C::Output => PowerIOError::new_err(msg),
    };
    with_code(err, code)
}

/// Attach the diagnostic code as a `.code` attribute on the exception value,
/// the Python counterpart of `Error::code()`.
fn with_code(err: PyErr, code: &'static str) -> PyErr {
    Python::attach(|py| {
        let _ = err.value(py).setattr("code", code);
    });
    err
}

fn core_pyerr(e: powerio_tx::Error) -> PyErr {
    // Hand I/O to PyO3 by value so it picks the precise `OSError` subclass.
    if let powerio_tx::Error::Io(io) = e {
        return io.into();
    }
    let category = e.category();
    let code = e.code().code;
    categorized_pyerr(category, code, e.to_string())
}

fn to_pyerr(e: powerio_matrix::Error) -> PyErr {
    use powerio_matrix::Error as E;
    match e {
        E::Io(io) => io.into(),
        E::Transmission(inner) => core_pyerr(inner),
        other => {
            let category = other.category();
            let code = other.code().code;
            categorized_pyerr(category, code, other.to_string())
        }
    }
}

/// Convert an output path to a `String`, raising rather than returning a lossily
/// mangled path that no longer opens the file that was written.
fn path_to_str(p: &std::path::Path) -> PyResult<String> {
    p.to_str().map(str::to_owned).ok_or_else(|| {
        PowerIOError::new_err(format!(
            "output path is not valid UTF-8 and cannot be returned as a string: {}",
            p.display()
        ))
    })
}

/// `bx` → `Bx`, `xb` → `Xb` (case- and separator-insensitive).
fn parse_scheme(s: &str) -> PyResult<Scheme> {
    match normalize(s).as_str() {
        "bx" => Ok(Scheme::Bx),
        "xb" => Ok(Scheme::Xb),
        other => Err(PyValueError::new_err(format!(
            "unknown scheme {other:?}; expected 'bx' or 'xb'"
        ))),
    }
}

/// Parse one stable 1.0 branch susceptance formula name.
fn parse_formula(s: &str) -> PyResult<BranchSusceptanceFormula> {
    BranchSusceptanceFormula::from_formula_name(s).ok_or_else(|| {
        PyValueError::new_err(format!(
            "unknown branch susceptance formula {s:?}; expected \
             'series_susceptance', 'tap_adjusted_reactance', 'reactance_only', \
             'tap_adjusted_series_susceptance', or 'series_susceptance_no_phase_shift'"
        ))
    })
}

/// PTDF/LODF options from the Python keywords. The solver defaults to `auto`,
/// which is dense below the reduced-dimension threshold and the sparse
/// Cholesky path above it — the same policy the CLI `sensitivities` command
/// applies, so a very large case cannot force the dense n×n factorization
/// from Python.
fn sensitivity_options(
    formula: Option<&str>,
    solver: Option<&str>,
) -> PyResult<SensitivityOptions> {
    let formula = parse_formula(formula.unwrap_or("series_susceptance"))?;
    let solver = match normalize(solver.unwrap_or("auto")).as_str() {
        "auto" => SensitivitySolver::Auto,
        "dense" => SensitivitySolver::Dense,
        "sparse" => SensitivitySolver::Sparse,
        other => {
            return Err(PyValueError::new_err(format!(
                "unknown solver {other:?}; expected 'auto', 'dense', or 'sparse'"
            )));
        }
    };
    Ok(SensitivityOptions {
        formula,
        solver,
        ..SensitivityOptions::default()
    })
}

/// Convert one core emission result to the private dictionary consumed by the
/// Python wrapper. Memory artifacts carry bytes; committed artifacts carry
/// their filesystem path. The public wrapper turns these records into
/// `Artifact` and `EmitResult` values.
fn emit_result_to_py<'py>(
    py: Python<'py>,
    result: powerio_core::EmitResult,
) -> PyResult<Bound<'py, PyDict>> {
    let element_map = result.element_map().map(powerio_core::ElementMap::to_json);
    let output = inventory_to_py(py, result)?;
    output.set_item("element_map", element_map)?;
    Ok(output)
}

// An intermediate PyPSA inventory is consumed immediately. Its element
// map is checked by the writer but need not cross the binding as JSON.
fn inventory_to_py<'py>(
    py: Python<'py>,
    result: powerio_core::EmitResult,
) -> PyResult<Bound<'py, PyDict>> {
    let layout = match result.layout() {
        powerio_core::OutputLayout::File => "file",
        powerio_core::OutputLayout::Directory => "directory",
    };
    let fidelity = match result.fidelity() {
        powerio_core::Fidelity::ExactSameFormat => "exact_same_format",
        powerio_core::Fidelity::Canonical => "canonical",
    };
    let diagnostics: Vec<_> = result
        .diagnostics()
        .iter()
        .map(PyDiagnostic::from)
        .collect();
    let artifacts = PyList::empty(py);
    match result.into_output() {
        powerio_core::EmittedOutput::Memory {
            artifacts: memory_artifacts,
        } => {
            for artifact in memory_artifacts {
                let record = PyDict::new(py);
                record.set_item("name", artifact.name().as_str())?;
                record.set_item("data", PyBytes::new(py, artifact.bytes()))?;
                record.set_item("path", py.None())?;
                artifacts.append(record)?;
            }
        }
        powerio_core::EmittedOutput::Path {
            root,
            artifacts: paths,
        } => {
            for path in paths {
                let name = if layout == "directory" {
                    path.strip_prefix(&root)
                        .ok()
                        .and_then(std::path::Path::to_str)
                        .map(str::to_owned)
                        .unwrap_or_else(|| path.to_string_lossy().into_owned())
                } else {
                    path.file_name()
                        .and_then(std::ffi::OsStr::to_str)
                        .map(str::to_owned)
                        .unwrap_or_else(|| path.to_string_lossy().into_owned())
                };
                let record = PyDict::new(py);
                record.set_item("name", name)?;
                record.set_item("data", py.None())?;
                record.set_item("path", path_to_str(&path)?)?;
                artifacts.append(record)?;
            }
        }
        _ => {
            return Err(PowerIOError::new_err(
                "this powerio build returned an unsupported output type",
            ));
        }
    }
    let output = PyDict::new(py);
    output.set_item("artifacts", artifacts)?;
    output.set_item("layout", layout)?;
    output.set_item("fidelity", fidelity)?;
    output.set_item("diagnostics", diagnostics)?;
    Ok(output)
}

/// A JSON serialization failure in this binding's own writer, raised on the
/// base class with the emit code, the same classification `Error::code()`
/// gave it when the stored document owned the writer.
fn serialize_pyerr(e: serde_json::Error) -> PyErr {
    categorized_pyerr(
        powerio_tx::ErrorCategory::Output,
        powerio::codes::EMIT_MODULE_SERIALIZE_FAILED.code,
        e.to_string(),
    )
}

/// One list of 1.0 diagnostic records as the JSON array every diagnostics
/// surface (a stored module, a parsed network, the balanced lowering
/// readiness report) publishes: code, severity, message, and target, the
/// last `null` when the finding carries none.
fn diagnostics_json_array(diagnostics: &[powerio_core::Diagnostic]) -> Vec<serde_json::Value> {
    diagnostics
        .iter()
        .map(|diagnostic| {
            serde_json::json!({
                "code": diagnostic.code(),
                "severity": format!("{:?}", diagnostic.severity()).to_lowercase(),
                "message": diagnostic.message(),
                "target": diagnostic.target(),
            })
        })
        .collect()
}

/// Normalize an API spelling for case insensitive matching.
fn normalize(s: &str) -> String {
    s.to_ascii_lowercase().replace(['-', '_'], "")
}

/// Return a sparse matrix as a `(data, row, col, (nrows, ncols))` tuple of
/// plain Python lists. A CSR input is walked borrowed; any other storage is
/// converted to CSR once so `outer_iterator()` yields rows. Indices narrow to
/// `i32`. The narrowing is guarded: a dimension past `i32::MAX` raises rather
/// than wrapping to negative indices.
fn coo_triplets<'py>(py: Python<'py>, m: &CsMat<f64>) -> PyResult<Bound<'py, PyAny>> {
    if m.rows() > i32::MAX as usize || m.cols() > i32::MAX as usize {
        return Err(PyValueError::new_err(format!(
            "matrix is {}x{}; an index exceeds i32 range; rebuild with i64 indices",
            m.rows(),
            m.cols()
        )));
    }
    // Walk a CSR view borrowed; only deep-copy when the storage isn't already CSR.
    let csr;
    let view = if m.is_csr() {
        m.view()
    } else {
        csr = m.to_csr();
        csr.view()
    };
    let nnz = view.nnz();
    let mut data: Vec<f64> = Vec::with_capacity(nnz);
    let mut rows: Vec<i32> = Vec::with_capacity(nnz);
    let mut cols: Vec<i32> = Vec::with_capacity(nnz);
    for (r, row) in view.outer_iterator().enumerate() {
        for (c, &v) in row.iter() {
            data.push(v);
            rows.push(r as i32);
            cols.push(c as i32);
        }
    }
    let shape = (view.rows(), view.cols());
    Ok((data, rows, cols, shape).into_pyobject(py)?.into_any())
}

fn build_options(
    scheme: Scheme,
    include_taps: bool,
    include_shifts: bool,
    skip_zero_impedance: bool,
) -> BuildOptions {
    BuildOptions {
        scheme,
        include_taps,
        include_shifts,
        skip_zero_impedance,
    }
}

/// Low level handle around a parsed [`BalancedNetwork`]. The public `powerio.BalancedNetwork`
/// (pure Python) wraps this: the IO getters and topology methods delegate
/// straight to it, and the matrix methods turn its COO tuples into scipy.
///
/// The derived [`IndexCore`] is built on the first matrix or topology query and
/// cached alongside the immutable network. Metadata and table queries do not
/// allocate the bus-id map or per-bus analysis vectors.
#[pyclass(name = "_BalancedNetwork", module = "powerio._powerio")]
pub struct PyBalancedNetwork {
    /// The parsed module: the typed network plus retained source and the
    /// reader's findings. Same format writes echo the retained bytes exactly;
    /// a handle built from a bare network writes canonically.
    module: powerio_core::PioModule<BalancedNetwork>,
    core: OnceLock<IndexCore>,
}

impl PyBalancedNetwork {
    fn inner(&self) -> &BalancedNetwork {
        self.module.value()
    }

    fn core(&self) -> &IndexCore {
        self.core.get_or_init(|| IndexCore::build(self.inner()))
    }

    fn diagnostics(&self) -> &[powerio_core::Diagnostic] {
        self.module.diagnostics()
    }

    fn dc_operators(&self, formula: &str, skip_zero_impedance: bool) -> PyResult<DcOperators> {
        let formula = parse_formula(formula)?;
        let instance = powerio_prob::DcPfInstance::from_network(self.inner().clone())
            .map_err(|error| core_error_pyerr(&error))?
            .with_branch_susceptance_formula(formula);
        let options = DcOperatorOptions::new().with_skip_zero_impedance(skip_zero_impedance);
        DcOperators::build_with(&instance, &options).map_err(|error| core_error_pyerr(&error))
    }
}

/// Private transport for the Python SincalReadOptions fields.
type SincalBalancedSelection = (Option<i64>, Option<f64>, Option<String>);
type SincalSelection = (Option<i64>, Option<f64>, Option<String>, bool);
/// Private transport for the OpenDSS limits: include bytes, properties.
type DssLimits = (Option<usize>, Option<usize>);

fn apply_dss_limits(options: &mut powerio::ParseOptions, limits: Option<DssLimits>) {
    let Some((include_bytes, properties)) = limits else {
        return;
    };
    let mut limits = powerio_dist::DssReadLimits::default();
    if let Some(bytes) = include_bytes {
        limits = limits.max_include_bytes(bytes);
    }
    if let Some(count) = properties {
        limits = limits.max_properties(count);
    }
    options.dss_limits = Some(limits);
}

fn dss_simulation_import_options(
    override_controls_off: bool,
    load_law_policy: &str,
    limits: Option<DssLimits>,
) -> PyResult<powerio::DssSimulationImportOptions> {
    let policy = match load_law_policy {
        "qualified_dss_subset" => powerio::LoadLawQualificationPolicy::QualifiedDssSubset,
        "native_solver_laws" => powerio::LoadLawQualificationPolicy::NativeSolverLaws,
        other => {
            return Err(PyValueError::new_err(format!(
                "unknown load_law_policy `{other}`; expected `qualified_dss_subset` or `native_solver_laws`"
            )));
        }
    };
    let mut read_limits = powerio_dist::DssReadLimits::default();
    if let Some((include_bytes, properties)) = limits {
        if let Some(bytes) = include_bytes {
            read_limits = read_limits.max_include_bytes(bytes);
        }
        if let Some(count) = properties {
            read_limits = read_limits.max_properties(count);
        }
    }
    Ok(powerio::DssSimulationImportOptions::default()
        .with_controls_off_override(override_controls_off)
        .with_load_law_policy(policy)
        .with_read_limits(read_limits))
}

fn parse_options(
    format: Option<&str>,
    sincal: Option<SincalSelection>,
    balanced: Option<SincalBalancedSelection>,
) -> PyResult<powerio::ParseOptions> {
    let mut options = powerio::ParseOptions::default();
    if let Some(format) = format {
        options = options
            .format(format)
            .map_err(|error| core_error_pyerr(&error))?;
    }
    if let Some((variant, snapshot_hours, acquired_tables, assume_inactive_source_controls)) =
        sincal
    {
        let mut selection = powerio_tnd::formats::sincal::SincalReadOptions::default();
        selection.variant = variant;
        selection.snapshot_hours = snapshot_hours;
        selection.acquired_tables = acquired_tables;
        selection.assume_inactive_source_controls = assume_inactive_source_controls;
        options.sincal_multiconductor = Some(selection);
    }
    if let Some((variant, snapshot_hours, acquired_tables)) = balanced {
        let mut selection = powerio_tnd::formats::sincal::SincalBalancedReadOptions::default();
        selection.variant = variant;
        selection.snapshot_hours = snapshot_hours;
        selection.acquired_tables = acquired_tables;
        options.sincal_balanced = Some(selection);
    }
    Ok(options)
}

fn core_error_pyerr(error: &powerio_core::Error) -> PyErr {
    // Parse and Data map onto their subclasses so callers see one error
    // taxonomy whichever Rust layer raised the failure.
    let err = match error.category() {
        powerio_core::ErrorCategory::Parse => PowerIOParseError::new_err(error.to_string()),
        powerio_core::ErrorCategory::Data => PowerIODataError::new_err(error.to_string()),
        _ => PowerIOError::new_err(error.to_string()),
    };
    Python::attach(|py| {
        if let Some(diagnostic) = error.diagnostics().first() {
            let _ = err.value(py).setattr("code", diagnostic.code());
        }
        let diagnostics: Vec<_> = error.diagnostics().iter().map(PyDiagnostic::from).collect();
        let _ = err.value(py).setattr("diagnostics", diagnostics);
    });
    err
}

/// Projects a source acquisition failure with an operating system cause onto
/// the precise `OSError` subclass with the path attached.
fn core_open_pyerr(path: &std::path::Path, error: &powerio_core::Error) -> PyErr {
    let mut cause = std::error::Error::source(error);
    while let Some(inner) = cause {
        if let Some(io) = inner.downcast_ref::<std::io::Error>()
            && let Some(errno) = io.raw_os_error()
        {
            return pyo3::exceptions::PyOSError::new_err((
                errno,
                io.to_string(),
                path.display().to_string(),
            ));
        }
        cause = inner.source();
    }
    core_error_pyerr(error)
}

fn ensure_line_classification(network: &BalancedNetwork) -> PyResult<()> {
    if network.is_normalized() {
        return Err(PyValueError::new_err(
            "line counts require an unnormalized network; normalized taps do not retain equipment classification",
        ));
    }
    Ok(())
}

/// Wrap a parsed module as a `PyBalancedNetwork`, retaining the reader's findings
/// and deferring the derived analysis index until a query needs it.
fn case_from_module(module: powerio_core::PioModule<BalancedNetwork>) -> PyBalancedNetwork {
    PyBalancedNetwork {
        core: OnceLock::new(),
        module,
    }
}

/// Wrap a bare network with findings: derived handles carry no retained
/// source and write canonically.
fn case_from_parts(
    network: BalancedNetwork,
    diagnostics: Vec<powerio_core::Diagnostic>,
) -> PyBalancedNetwork {
    let mut module = powerio_core::PioModule::new(network);
    for diagnostic in diagnostics {
        // A refusal here can only be the record cap; the finding that does
        // not fit is dropped rather than failing the handle it annotates.
        let _ = module.add_diagnostic(diagnostic);
    }
    case_from_module(module)
}

fn active_power_control_to_py<'py>(
    py: Python<'py>,
    control: Option<&powerio_tx::ActivePowerControl>,
) -> PyResult<Bound<'py, PyAny>> {
    let Some(control) = control else {
        return Ok(py.None().into_bound(py));
    };
    let value = PyDict::new(py);
    value.set_item("participate", control.participate)?;
    value.set_item("droop_percent", control.droop_percent)?;
    value.set_item("participation_factor", control.participation_factor)?;
    value.set_item(
        "minimum_target_active_power_mw",
        control.minimum_target_active_power_mw,
    )?;
    value.set_item(
        "maximum_target_active_power_mw",
        control.maximum_target_active_power_mw,
    )?;
    Ok(value.into_any())
}

fn generator_energy_source_name(value: powerio_tx::GeneratorEnergySource) -> &'static str {
    match value {
        powerio_tx::GeneratorEnergySource::Hydro => "hydro",
        powerio_tx::GeneratorEnergySource::Nuclear => "nuclear",
        powerio_tx::GeneratorEnergySource::Wind => "wind",
        powerio_tx::GeneratorEnergySource::Thermal => "thermal",
        powerio_tx::GeneratorEnergySource::Solar => "solar",
        powerio_tx::GeneratorEnergySource::Other => "other",
        _ => "unknown",
    }
}

fn terminal_reference_to_py<'py>(
    py: Python<'py>,
    reference: Option<&powerio_tx::TerminalReference>,
) -> PyResult<Bound<'py, PyAny>> {
    let Some(reference) = reference else {
        return Ok(py.None().into_bound(py));
    };
    let equipment = PyDict::new(py);
    equipment.set_item("component_type", reference.equipment.component_type())?;
    equipment.set_item("local_id", reference.equipment.local_id())?;
    let value = PyDict::new(py);
    value.set_item("equipment", equipment)?;
    value.set_item("terminal", reference.terminal)?;
    Ok(value.into_any())
}

fn transformer_control_to_py<'py>(
    py: Python<'py>,
    control: Option<&powerio_tx::TransformerControl>,
) -> PyResult<Bound<'py, PyAny>> {
    let Some(control) = control else {
        return Ok(py.None().into_bound(py));
    };
    let value = PyDict::new(py);
    let mode = match control.mode {
        powerio_tx::TransformerControlMode::Fixed => "fixed",
        powerio_tx::TransformerControlMode::Voltage => "voltage",
        powerio_tx::TransformerControlMode::ReactiveFlow => "reactive_flow",
        powerio_tx::TransformerControlMode::ActiveFlow => "active_flow",
        powerio_tx::TransformerControlMode::DcLineQuantity => "dc_line_quantity",
        powerio_tx::TransformerControlMode::AsymmetricActiveFlow => "asymmetric_active_flow",
        _ => "unknown",
    };
    value.set_item("mode", mode)?;
    value.set_item("enabled", control.enabled)?;
    value.set_item("controlled_bus", control.controlled_bus.map(|bus| bus.0))?;
    value.set_item(
        "controlled_bus_on_winding_side",
        control.controlled_bus_on_winding_side,
    )?;
    value.set_item(
        "regulating_terminal",
        terminal_reference_to_py(py, control.regulating_terminal.as_ref())?,
    )?;
    value.set_item("tap_min", control.tap_min)?;
    value.set_item("tap_max", control.tap_max)?;
    value.set_item("band_min", control.band_min)?;
    value.set_item("band_max", control.band_max)?;
    value.set_item("tap_position_count", control.ntp)?;
    value.set_item("mva_base", control.mva_base)?;
    value.set_item("winding_connection_angle", control.winding_connection_angle)?;
    Ok(value.into_any())
}

#[pymethods]
impl PyBalancedNetwork {
    // --- metadata -------------------------------------------------------

    #[getter]
    fn name(&self) -> String {
        self.inner().name().clone()
    }

    #[getter]
    fn base_mva(&self) -> f64 {
        self.inner().base_mva()
    }

    #[getter]
    fn base_frequency(&self) -> f64 {
        self.inner().base_frequency()
    }

    #[getter]
    fn source_format(&self) -> String {
        self.inner().source_format().name().to_owned()
    }

    #[getter]
    fn n_buses(&self) -> usize {
        self.inner().buses().len()
    }

    #[getter]
    fn n_branches(&self) -> usize {
        self.inner().branches().len()
    }

    /// AC line branches in an unnormalized network, excluding transformers.
    #[getter]
    fn n_lines(&self) -> PyResult<usize> {
        let network = self.inner();
        ensure_line_classification(network)?;
        Ok(network
            .branches()
            .iter()
            .filter(|branch| !branch.is_transformer())
            .count())
    }

    /// Substations in the retained source hierarchy.
    #[getter]
    fn n_substations(&self) -> usize {
        self.inner()
            .detailed_connectivity()
            .as_ref()
            .map_or(0, |details| details.substations.len())
    }

    #[getter]
    fn n_generators(&self) -> usize {
        self.inner().generators().len()
    }

    #[getter]
    fn n_loads(&self) -> usize {
        self.inner().loads().len()
    }

    #[getter]
    fn n_shunts(&self) -> usize {
        self.inner().shunts().len()
    }

    #[getter]
    fn n_static_var_compensators(&self) -> usize {
        self.inner().static_var_compensators().len()
    }

    #[getter]
    fn n_switches(&self) -> usize {
        self.inner().switches().len()
    }

    #[getter]
    fn n_storage(&self) -> usize {
        self.inner().storage().len()
    }

    #[getter]
    fn n_hvdc(&self) -> usize {
        self.inner().hvdc().len()
    }

    #[getter]
    fn n_transformers_3w(&self) -> usize {
        self.inner().transformers_3w().len()
    }

    #[getter]
    fn n_areas(&self) -> usize {
        self.inner().areas().len()
    }

    /// Native electrical table counts, without materializing Python rows.
    /// Lines exclude transformer branches; loads include equivalent injections
    /// mapped to the load table. Substations are the retained source hierarchy.
    fn component_counts<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let counts = PyDict::new(py);
        counts.set_item("lines", self.n_lines()?)?;
        counts.set_item("generators", self.n_generators())?;
        counts.set_item("loads", self.n_loads())?;
        counts.set_item("substations", self.n_substations())?;
        Ok(counts)
    }

    /// The exact source neutral hierarchy and connectivity records, or
    /// `None` when the source supplied only the balanced calculation tables.
    /// Python's network tables are immutable dictionary copies, so this uses
    /// the same representation as `hvdc`, `transformers_3w`, and `areas`.
    #[getter]
    fn detailed_connectivity<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let Some(details) = self.inner().detailed_connectivity().as_deref() else {
            return Ok(py.None().into_bound(py));
        };
        let value = serde_json::to_value(details).map_err(serialize_pyerr)?;
        json_value_to_py(py, &value)
    }

    #[getter]
    fn is_radial(&self) -> bool {
        IndexedNetwork::with_core(self.inner(), self.core()).is_radial()
    }

    /// The number of connected components, in power system terminology.
    #[getter]
    fn n_islands(&self) -> usize {
        IndexedNetwork::with_core(self.inner(), self.core()).calc_island_count()
    }

    /// Dense `[0, n)` index of the single reference bus. Raises if not exactly
    /// one reference bus is present; for the multi-reference case use
    /// :meth:`reference_bus_indices`.
    fn reference_bus_index(&self) -> PyResult<usize> {
        IndexedNetwork::with_core(self.inner(), self.core())
            .reference_bus_index()
            .map_err(core_pyerr)
    }

    /// Dense `[0, n)` indices of every reference (slack) bus, ascending. May be
    /// empty (no reference) or hold several (a slack per island, or a normalized
    /// case that kept the file's multiple references).
    fn reference_bus_indices(&self) -> Vec<usize> {
        IndexedNetwork::with_core(self.inner(), self.core()).reference_bus_indices()
    }

    // --- tables (the format-neutral BalancedNetwork, as dict rows) --------------

    #[getter]
    fn buses<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let mut rows: Vec<Bound<'py, PyDict>> = Vec::with_capacity(self.inner().buses().len());
        for b in self.inner().buses() {
            let d = PyDict::new(py);
            d.set_item("id", b.id.0)?;
            d.set_item("kind", b.kind.as_str())?;
            d.set_item("vm", b.vm)?;
            d.set_item("va", b.va)?;
            d.set_item("base_kv", b.base_kv)?;
            d.set_item("area", b.area)?;
            d.set_item("zone", b.zone)?;
            d.set_item("vmax", b.vmax)?;
            d.set_item("vmin", b.vmin)?;
            d.set_item("uid", b.uid.as_deref())?;
            rows.push(d);
        }
        PyList::new(py, rows)
    }

    #[getter]
    fn loads<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let mut rows: Vec<Bound<'py, PyDict>> = Vec::with_capacity(self.inner().loads().len());
        for l in self.inner().loads() {
            let d = PyDict::new(py);
            d.set_item("bus", l.bus.0)?;
            d.set_item("p", l.p)?;
            d.set_item("q", l.q)?;
            d.set_item("in_service", l.in_service)?;
            d.set_item("uid", l.uid.as_deref())?;
            rows.push(d);
        }
        PyList::new(py, rows)
    }

    #[getter]
    fn shunts<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let mut rows: Vec<Bound<'py, PyDict>> = Vec::with_capacity(self.inner().shunts().len());
        for s in self.inner().shunts() {
            let d = PyDict::new(py);
            d.set_item("bus", s.bus.0)?;
            d.set_item("g", s.g)?;
            d.set_item("b", s.b)?;
            d.set_item("in_service", s.in_service)?;
            d.set_item("section_count", s.section_count)?;
            d.set_item("uid", s.uid.as_deref())?;
            rows.push(d);
        }
        PyList::new(py, rows)
    }

    #[getter]
    fn static_var_compensators<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        balanced_field_to_py(py, self.inner(), "static_var_compensators")
    }

    #[getter]
    fn branches<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let mut rows: Vec<Bound<'py, PyDict>> = Vec::with_capacity(self.inner().branches().len());
        for br in self.inner().branches() {
            let d = PyDict::new(py);
            d.set_item("name", br.name.as_deref())?;
            d.set_item("from_id", br.from.0)?;
            d.set_item("to_id", br.to.0)?;
            d.set_item("r", br.r)?;
            d.set_item("x", br.x)?;
            let charging = br.calc_terminal_charging();
            d.set_item("b", br.calc_total_charging_b())?;
            d.set_item("g_fr", charging.g_fr)?;
            d.set_item("b_fr", charging.b_fr)?;
            d.set_item("g_to", charging.g_to)?;
            d.set_item("b_to", charging.b_to)?;
            d.set_item("rate_a", br.rate_a)?;
            d.set_item("rate_b", br.rate_b)?;
            d.set_item("rate_c", br.rate_c)?;
            let mut rating_sets = Vec::with_capacity(br.rating_sets.len());
            for rating in &br.rating_sets {
                let item = PyDict::new(py);
                item.set_item("name", &rating.name)?;
                item.set_item("rate_mva", rating.rate_mva)?;
                rating_sets.push(item);
            }
            d.set_item("rating_sets", PyList::new(py, rating_sets)?)?;
            d.set_item("c_rating_a", br.current_ratings.map(|r| r.c_rating_a))?;
            d.set_item("c_rating_b", br.current_ratings.map(|r| r.c_rating_b))?;
            d.set_item("c_rating_c", br.current_ratings.map(|r| r.c_rating_c))?;
            d.set_item("tap", br.tap)?;
            d.set_item("shift", br.shift)?;
            d.set_item("in_service", br.in_service)?;
            d.set_item("angmin", br.angmin)?;
            d.set_item("angmax", br.angmax)?;
            d.set_item(
                "control",
                transformer_control_to_py(py, br.control.as_ref())?,
            )?;
            d.set_item("pf", br.solution.map(|s| s.pf))?;
            d.set_item("qf", br.solution.map(|s| s.qf))?;
            d.set_item("pt", br.solution.map(|s| s.pt))?;
            d.set_item("qt", br.solution.map(|s| s.qt))?;
            d.set_item("uid", br.uid.as_deref())?;
            rows.push(d);
        }
        PyList::new(py, rows)
    }

    #[getter]
    fn switches<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let mut rows: Vec<Bound<'py, PyDict>> = Vec::with_capacity(self.inner().switches().len());
        for sw in self.inner().switches() {
            let d = PyDict::new(py);
            d.set_item("from_id", sw.from.0)?;
            d.set_item("to_id", sw.to.0)?;
            d.set_item("closed", sw.closed)?;
            d.set_item("thermal_rating", sw.thermal_rating)?;
            d.set_item("current_rating", sw.current_rating)?;
            d.set_item("pf", sw.pf)?;
            d.set_item("qf", sw.qf)?;
            d.set_item("pt", sw.pt)?;
            d.set_item("qt", sw.qt)?;
            d.set_item("uid", sw.uid.as_deref())?;
            rows.push(d);
        }
        PyList::new(py, rows)
    }

    #[getter]
    fn generators<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let mut rows: Vec<Bound<'py, PyDict>> = Vec::with_capacity(self.inner().generators().len());
        for g in self.inner().generators() {
            let d = PyDict::new(py);
            d.set_item("bus", g.bus.0)?;
            d.set_item(
                "energy_source",
                generator_energy_source_name(g.energy_source),
            )?;
            d.set_item("pg", g.pg)?;
            d.set_item("qg", g.qg)?;
            d.set_item("pmax", g.pmax)?;
            d.set_item("pmin", g.pmin)?;
            d.set_item("qmax", g.qmax)?;
            d.set_item("qmin", g.qmin)?;
            d.set_item("vg", g.vg)?;
            d.set_item("mbase", g.mbase)?;
            d.set_item("in_service", g.in_service)?;
            d.set_item("voltage_regulation_on", g.voltage_regulation_on)?;
            d.set_item("regulated_bus", g.regulated_bus.map(|bus| bus.0))?;
            d.set_item(
                "regulating_terminal",
                terminal_reference_to_py(py, g.regulating_terminal.as_ref())?,
            )?;
            // The MATPOWER gen columns past PMIN, in column order, `None` where
            // the source carried no value. A list, not a name-keyed dict: the
            // consumer that wants them (the ppc bridge) wants the column order,
            // and an absent value is what separates "no ramp limit" from "a
            // ramp limit of zero".
            d.set_item("caps", g.caps.to_vec())?;
            match &g.cost {
                Some(c) => {
                    let cd = PyDict::new(py);
                    cd.set_item("model", c.model)?;
                    cd.set_item("startup", c.startup)?;
                    cd.set_item("shutdown", c.shutdown)?;
                    cd.set_item("ncost", c.ncost)?;
                    cd.set_item("coeffs", &c.coeffs)?;
                    d.set_item("cost", cd)?;
                }
                None => d.set_item("cost", py.None())?,
            }
            d.set_item(
                "active_power_control",
                active_power_control_to_py(py, g.active_power_control.as_ref())?,
            )?;
            d.set_item("uid", g.uid.as_deref())?;
            rows.push(d);
        }
        PyList::new(py, rows)
    }

    /// Complete storage rows using the balanced model's own serialized field
    /// names. Returning copies keeps the native network immutable.
    #[getter]
    fn storage<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        balanced_field_to_py(py, self.inner(), "storage")
    }

    /// Complete HVDC rows using the balanced model's own serialized field
    /// names. Returning copies keeps the native network immutable.
    #[getter]
    fn hvdc<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        balanced_field_to_py(py, self.inner(), "hvdc")
    }

    /// Complete three winding transformer rows using the balanced model's
    /// own serialized field names.
    #[getter]
    fn transformers_3w<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        balanced_field_to_py(py, self.inner(), "transformers_3w")
    }

    /// Complete area rows using the balanced model's own serialized field
    /// names.
    #[getter]
    fn areas<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        balanced_field_to_py(py, self.inner(), "areas")
    }

    fn calc_connectivity_report<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let r = IndexedNetwork::with_core(self.inner(), self.core()).calc_connectivity_report();
        let d = PyDict::new(py);
        d.set_item("n_buses", r.n_buses)?;
        d.set_item("n_branches_in_service", r.n_branches_in_service)?;
        d.set_item("n_components", r.n_components)?;
        d.set_item("isolated_buses", r.isolated_buses)?;
        Ok(d)
    }

    /// The AC bus balance at the voltages this case stores, with every
    /// device at its stated output: per bus columns in analysis bus order,
    /// island totals, and the ranked largest mismatches.
    #[pyo3(signature = (*, top_k=20, hvdc="fixed_injection", low_impedance_threshold=1e-3, merge_zero_impedance=false, lcc_reactive_power="converter_model"))]
    #[allow(clippy::too_many_arguments)]
    fn calc_stated_state_mismatch<'py>(
        &self,
        py: Python<'py>,
        top_k: usize,
        hvdc: &str,
        low_impedance_threshold: f64,
        merge_zero_impedance: bool,
        lcc_reactive_power: &str,
    ) -> PyResult<Bound<'py, PyDict>> {
        let lcc = match normalize(lcc_reactive_power).as_str() {
            "convertermodel" => powerio_matrix::LccReactivePower::ConverterModel,
            "stated" => powerio_matrix::LccReactivePower::Stated,
            other => {
                return Err(PyValueError::new_err(format!(
                    "unknown lcc_reactive_power {other:?}; expected 'converter_model' or 'stated'"
                )));
            }
        };
        let treatment = match normalize(hvdc).as_str() {
            "fixedinjection" => powerio_tx::HvdcTreatment::FixedInjection,
            "ignore" => powerio_tx::HvdcTreatment::Ignore,
            other => {
                return Err(PyValueError::new_err(format!(
                    "unknown hvdc treatment {other:?}; expected 'fixed_injection' or 'ignore'"
                )));
            }
        };
        let mut options = powerio_matrix::StatedStateOptions::default()
            .with_hvdc_treatment(treatment)
            .with_top_k(top_k)
            .with_low_impedance_threshold(low_impedance_threshold)
            .with_lcc_reactive_power(lcc);
        let merged;
        let network = if merge_zero_impedance {
            let (network, merge, _) = powerio_prob::merge_zero_impedance_buses(self.inner())
                .map_err(|error| core_error_pyerr(&error))?;
            options = options.with_merged_buses(merge.merged_buses);
            merged = network;
            &merged
        } else {
            self.inner()
        };
        let mismatch =
            powerio_matrix::calc_stated_state_mismatch(network, &options).map_err(to_pyerr)?;
        let d = PyDict::new(py);
        d.set_item(
            "bus_ids",
            mismatch.buses.iter().map(|b| b.bus.0).collect::<Vec<_>>(),
        )?;
        d.set_item(
            "island",
            mismatch.buses.iter().map(|b| b.island).collect::<Vec<_>>(),
        )?;
        d.set_item(
            "p_mw",
            mismatch.buses.iter().map(|b| b.p_mw).collect::<Vec<_>>(),
        )?;
        d.set_item(
            "q_mvar",
            mismatch.buses.iter().map(|b| b.q_mvar).collect::<Vec<_>>(),
        )?;
        d.set_item(
            "flags",
            mismatch
                .buses
                .iter()
                .map(|b| b.flags.names())
                .collect::<Vec<_>>(),
        )?;
        let islands = PyList::empty(py);
        for island in &mismatch.islands {
            let row = PyDict::new(py);
            row.set_item("n_buses", island.n_buses)?;
            row.set_item("p_mw", island.p_mw)?;
            row.set_item("q_mvar", island.q_mvar)?;
            row.set_item("abs_p_mw", island.abs_p_mw)?;
            row.set_item("abs_q_mvar", island.abs_q_mvar)?;
            row.set_item("largest_bus", island.largest_bus.0)?;
            islands.append(row)?;
        }
        d.set_item("islands", islands)?;
        d.set_item("top", mismatch.top.clone())?;
        d.set_item("total_abs_p_mw", mismatch.calc_total_abs_p_mw())?;
        d.set_item("total_abs_q_mvar", mismatch.calc_total_abs_q_mvar())?;
        d.set_item("max_magnitude_mva", mismatch.calc_max_magnitude_mva())?;
        let diagnostics: Vec<PyDiagnostic> = mismatch
            .diagnostics
            .iter()
            .map(PyDiagnostic::from)
            .collect();
        d.set_item("diagnostics", diagnostics)?;
        Ok(d)
    }

    /// Active and reactive power entering every analysis branch at both
    /// ends, at the voltages this case stores, MW and MVAr.
    fn calc_stated_branch_flows<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let flows = powerio_matrix::calc_stated_branch_flows(self.inner()).map_err(to_pyerr)?;
        let d = PyDict::new(py);
        let sources = PyList::empty(py);
        for source in &flows.sources {
            let row = PyDict::new(py);
            match *source {
                powerio_matrix::AnalysisBranchSource::Branch { row: branch } => {
                    row.set_item("kind", "branch")?;
                    row.set_item("row", branch)?;
                }
                powerio_matrix::AnalysisBranchSource::ThreeWindingTransformerWinding {
                    transformer_row,
                    winding,
                } => {
                    row.set_item("kind", "three_winding_transformer_winding")?;
                    row.set_item("row", transformer_row)?;
                    row.set_item("winding", winding)?;
                }
                _ => row.set_item("kind", "other")?,
            }
            sources.append(row)?;
        }
        d.set_item("sources", sources)?;
        d.set_item("in_service", flows.in_service)?;
        d.set_item("p_from_mw", flows.p_from_mw)?;
        d.set_item("q_from_mvar", flows.q_from_mvar)?;
        d.set_item("p_to_mw", flows.p_to_mw)?;
        d.set_item("q_to_mvar", flows.q_to_mvar)?;
        Ok(d)
    }

    /// A normalized, computation-ready copy of this case: per unit, radians,
    /// out-of-service filtered, densely reindexed (1-based), bus types
    /// canonicalized. The raw case is unchanged; the result carries no retained
    /// source, so writing it serializes the per-unit model rather than echoing.
    fn to_normalized(&self) -> PyResult<PyBalancedNetwork> {
        let normalized = self.inner().to_normalized().map_err(core_pyerr)?;
        Ok(case_from_parts(normalized, self.diagnostics().to_vec()))
    }

    #[pyo3(signature = (*, clamp_angle_bounds=false, angle_bound_pad=None, closed_switches="merge", island_references="stated"))]
    fn to_normalized_with_options(
        &self,
        clamp_angle_bounds: bool,
        angle_bound_pad: Option<f64>,
        closed_switches: &str,
        island_references: &str,
    ) -> PyResult<PyBalancedNetwork> {
        let closed_switches = match closed_switches {
            "merge" => powerio_tx::ClosedSwitchPolicy::Merge,
            "refuse" => powerio_tx::ClosedSwitchPolicy::Refuse,
            "keep" => powerio_tx::ClosedSwitchPolicy::Keep,
            other => {
                return Err(PyValueError::new_err(format!(
                    "unknown closed_switches policy {other:?}; expected \"merge\", \"refuse\", or \"keep\""
                )));
            }
        };
        let island_references = match island_references {
            "stated" => powerio_tx::IslandReferencePolicy::Stated,
            "per_island" => powerio_tx::IslandReferencePolicy::PerIsland,
            other => {
                return Err(PyValueError::new_err(format!(
                    "unknown island_references policy {other:?}; expected \"stated\" or \"per_island\""
                )));
            }
        };
        let options = NormalizeOptions {
            clamp_angle_bounds,
            angle_bound_pad: angle_bound_pad.unwrap_or(POWER_MODELS_ANGLE_BOUND_PAD),
        };
        let settings = powerio_tx::NormalizeSettings::new(options)
            .with_closed_switches(closed_switches)
            .with_island_references(island_references);
        let (normalized, _) = self
            .inner()
            .to_normalized_with(&settings)
            .map_err(core_pyerr)?;
        let mut diagnostics = self.diagnostics().to_vec();
        diagnostics.extend(normalized.diagnostics);
        Ok(case_from_parts(normalized.network, diagnostics))
    }

    /// Merge the buses closed switches and zero impedance branches join.
    /// `zero_impedance` is `None`, `"exact"`, `"psse"`, or `"impedance"`;
    /// `"psse"` reads the case's stated threshold unless `threshold` names
    /// one, and `"impedance"` requires `threshold`.
    #[pyo3(signature = (*, closed_switches=true, zero_impedance=None, threshold=None, charging="fold"))]
    fn merge_buses(
        &self,
        closed_switches: bool,
        zero_impedance: Option<&str>,
        threshold: Option<f64>,
        charging: &str,
    ) -> PyResult<PyBusMerge> {
        use powerio_tx::{BusMergeRule, MergedCharging, ZeroImpedanceRule};
        let charging = match charging {
            "fold" => MergedCharging::FoldToShunt,
            "drop" => MergedCharging::Drop,
            other => {
                return Err(PyValueError::new_err(format!(
                    "unknown charging treatment {other:?}; expected \"fold\" or \"drop\""
                )));
            }
        };
        let branch_rule = match (zero_impedance, threshold) {
            (None, None) => None,
            (Some("exact"), None) => Some(ZeroImpedanceRule::Exact),
            (Some("psse"), Some(threshold)) => Some(ZeroImpedanceRule::PsseThreshold(threshold)),
            (Some("psse"), None) => {
                BusMergeRule::psse(self.inner())
                    .map_err(core_pyerr)?
                    .zero_impedance
            }
            (Some("impedance"), Some(threshold)) => {
                Some(ZeroImpedanceRule::ImpedanceMagnitude(threshold))
            }
            (Some("impedance"), None) => {
                return Err(PyValueError::new_err(
                    "zero_impedance=\"impedance\" requires a threshold",
                ));
            }
            (None | Some("exact"), Some(_)) => {
                return Err(PyValueError::new_err(
                    "threshold applies only to zero_impedance=\"psse\" or \"impedance\"",
                ));
            }
            (Some(other), _) => {
                return Err(PyValueError::new_err(format!(
                    "unknown zero_impedance rule {other:?}; expected \"exact\", \"psse\", or \"impedance\""
                )));
            }
        };
        let rule = BusMergeRule::new(closed_switches, branch_rule).with_charging(charging);
        let merge = self.inner().merge_buses(&rule).map_err(core_pyerr)?;
        let mut diagnostics = self.diagnostics().to_vec();
        diagnostics.extend(merge.diagnostics.iter().cloned());
        let network = case_from_parts(merge.network.clone(), diagnostics);
        Ok(PyBusMerge { merge, network })
    }

    // --- matrix calculations: each returns a COO tuple -----------------

    /// MATPOWER FDPF Bp matrix. `skip_zero_impedance=False` refuses a zero
    /// impedance branch (`r` and `x` both zero); pass `True` to drop it
    /// instead.
    #[pyo3(signature = (scheme=None, *, skip_zero_impedance=false))]
    fn bprime<'py>(
        &self,
        py: Python<'py>,
        scheme: Option<&str>,
        skip_zero_impedance: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        let opts = BuildOptions {
            scheme: parse_scheme(scheme.unwrap_or("bx"))?,
            skip_zero_impedance,
            ..BuildOptions::default()
        };
        let view = IndexedNetwork::with_core(self.inner(), self.core());
        let m = calc_bprime_matrix(&view, &opts).map_err(to_pyerr)?;
        coo_triplets(py, &m)
    }

    /// Calculate the PowerModels branch by bus incidence matrix.
    #[pyo3(signature = (formula="series_susceptance", *, skip_zero_impedance=false))]
    fn calc_incidence_matrix<'py>(
        &self,
        py: Python<'py>,
        formula: &str,
        skip_zero_impedance: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        coo_triplets(
            py,
            &self
                .dc_operators(formula, skip_zero_impedance)?
                .calc_incidence_matrix(),
        )
    }

    /// Calculate the per branch susceptances.
    #[pyo3(signature = (formula="series_susceptance", *, skip_zero_impedance=false))]
    fn calc_branch_susceptances(
        &self,
        formula: &str,
        skip_zero_impedance: bool,
    ) -> PyResult<Vec<f64>> {
        Ok(self
            .dc_operators(formula, skip_zero_impedance)?
            .calc_branch_susceptances()
            .to_vec())
    }

    /// Calculate `Bf = diag(b) A`, branches by buses.
    #[pyo3(signature = (formula="series_susceptance", *, skip_zero_impedance=false))]
    fn calc_branch_flow_matrix<'py>(
        &self,
        py: Python<'py>,
        formula: &str,
        skip_zero_impedance: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        coo_triplets(
            py,
            &self
                .dc_operators(formula, skip_zero_impedance)?
                .calc_branch_flow_matrix(),
        )
    }

    /// Calculate `B = A' diag(b) A`, buses by buses.
    #[pyo3(signature = (formula="series_susceptance", *, skip_zero_impedance=false))]
    fn calc_bus_susceptance_matrix<'py>(
        &self,
        py: Python<'py>,
        formula: &str,
        skip_zero_impedance: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        coo_triplets(
            py,
            &self
                .dc_operators(formula, skip_zero_impedance)?
                .calc_bus_susceptance_matrix(),
        )
    }

    /// Calculate `b .* shift` in branch order.
    #[pyo3(signature = (formula="series_susceptance", *, skip_zero_impedance=false))]
    fn calc_branch_phase_shift_injection(
        &self,
        formula: &str,
        skip_zero_impedance: bool,
    ) -> PyResult<Vec<f64>> {
        Ok(self
            .dc_operators(formula, skip_zero_impedance)?
            .calc_branch_phase_shift_injection())
    }

    /// Calculate `A' (b .* shift)` in bus order.
    #[pyo3(signature = (formula="series_susceptance", *, skip_zero_impedance=false))]
    fn calc_bus_phase_shift_injection(
        &self,
        formula: &str,
        skip_zero_impedance: bool,
    ) -> PyResult<Vec<f64>> {
        Ok(self
            .dc_operators(formula, skip_zero_impedance)?
            .calc_bus_phase_shift_injection())
    }

    /// Calculate the bus and branch axes the DC calculations share.
    #[pyo3(signature = (formula="series_susceptance", *, skip_zero_impedance=false))]
    fn calc_dc_index_map<'py>(
        &self,
        py: Python<'py>,
        formula: &str,
        skip_zero_impedance: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let operators = self.dc_operators(formula, skip_zero_impedance)?;
        let out = PyDict::new(py);
        out.set_item(
            "bus_ids",
            operators
                .bus_ids()
                .iter()
                .map(|bus| bus.0)
                .collect::<Vec<usize>>(),
        )?;
        out.set_item("branch_rows", operators.branch_rows().to_vec())?;
        out.set_item("branch_ids", operators.branch_identities().to_vec())?;
        out.set_item(
            "skipped_branch_rows",
            operators.skipped_branch_rows().to_vec(),
        )?;
        Ok(out)
    }

    /// Analysis identities for graph, sensitivity and admittance matrices.
    #[pyo3(signature = (*, zero_resistance=false, skip_zero_impedance=false))]
    fn _matrix_index_map<'py>(
        &self,
        py: Python<'py>,
        zero_resistance: bool,
        skip_zero_impedance: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let view = IndexedNetwork::with_core(self.inner(), self.core());
        let mut skipped = Vec::new();
        let mut branch_ids = Vec::new();
        for (row, branch) in view.in_service_branches() {
            if skip_zero_impedance {
                let resistance = if zero_resistance { 0.0 } else { branch.r };
                if powerio_tx::calc_series_admittance_of(resistance, branch.x, row)
                    .map_err(|error| to_pyerr(error.into()))?
                    .is_none()
                {
                    skipped.push(row);
                    continue;
                }
            }
            if branch.from != branch.to {
                branch_ids.push(
                    branch
                        .uid
                        .clone()
                        .unwrap_or_else(|| format!("branches:{row}")),
                );
            }
        }
        let out = PyDict::new(py);
        out.set_item(
            "bus_ids",
            view.network()
                .buses()
                .iter()
                .map(|bus| bus.id.0)
                .collect::<Vec<_>>(),
        )?;
        out.set_item("branch_ids", branch_ids)?;
        out.set_item("skipped_branch_rows", skipped)?;
        Ok(out)
    }

    /// Calculate `-Bf * va + b .* shift` in active branch order.
    #[pyo3(signature = (voltage_angles, formula="series_susceptance", *, skip_zero_impedance=false))]
    fn calc_branch_flow_dc(
        &self,
        voltage_angles: Vec<f64>,
        formula: &str,
        skip_zero_impedance: bool,
    ) -> PyResult<Vec<f64>> {
        self.dc_operators(formula, skip_zero_impedance)?
            .calc_branch_flow_dc(&voltage_angles)
            .map_err(|error| core_error_pyerr(&error))
    }

    /// Calculate `-B * va + p_shift` in bus order.
    #[pyo3(signature = (voltage_angles, formula="series_susceptance", *, skip_zero_impedance=false))]
    fn calc_bus_injection_dc(
        &self,
        voltage_angles: Vec<f64>,
        formula: &str,
        skip_zero_impedance: bool,
    ) -> PyResult<Vec<f64>> {
        self.dc_operators(formula, skip_zero_impedance)?
            .calc_bus_injection_dc(&voltage_angles)
            .map_err(|error| core_error_pyerr(&error))
    }

    /// MATPOWER FDPF Bpp matrix. `skip_zero_impedance` as in `bprime`.
    #[pyo3(signature = (scheme=None, *, skip_zero_impedance=false))]

    fn bdoubleprime<'py>(
        &self,
        py: Python<'py>,
        scheme: Option<&str>,
        skip_zero_impedance: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        let opts = BuildOptions {
            scheme: parse_scheme(scheme.unwrap_or("bx"))?,
            skip_zero_impedance,
            ..BuildOptions::default()
        };
        let view = IndexedNetwork::with_core(self.inner(), self.core());
        let m = calc_bdoubleprime_matrix(&view, &opts).map_err(to_pyerr)?;
        coo_triplets(py, &m)
    }

    /// `skip_zero_impedance` as in `bprime`.
    #[pyo3(signature = (*, include_taps=true, include_shifts=true, skip_zero_impedance=false))]
    fn lacpf<'py>(
        &self,
        py: Python<'py>,
        include_taps: bool,
        include_shifts: bool,
        skip_zero_impedance: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        let opts = build_options(
            Scheme::Bx,
            include_taps,
            include_shifts,
            skip_zero_impedance,
        );
        let view = IndexedNetwork::with_core(self.inner(), self.core());
        let m = calc_lacpf_matrix(&view, &opts).map_err(to_pyerr)?;
        coo_triplets(py, &m)
    }

    fn adjacency<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let view = IndexedNetwork::with_core(self.inner(), self.core());
        let m = calc_adjacency_matrix(&view).map_err(to_pyerr)?;
        coo_triplets(py, &m)
    }

    /// `(Re(Y_bus), Im(Y_bus))` as two COO tuples. `skip_zero_impedance` as
    /// in `bprime`.
    #[pyo3(signature = (*, include_taps=true, include_shifts=true, skip_zero_impedance=false))]
    fn ybus_parts<'py>(
        &self,
        py: Python<'py>,
        include_taps: bool,
        include_shifts: bool,
        skip_zero_impedance: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        let opts = build_options(
            Scheme::Bx,
            include_taps,
            include_shifts,
            skip_zero_impedance,
        );
        let view = IndexedNetwork::with_core(self.inner(), self.core());
        let yb = calc_admittance_matrix(&view, &opts).map_err(to_pyerr)?;
        let g = coo_triplets(py, &yb.g)?;
        let b = coo_triplets(py, &yb.b)?;
        Ok((g, b).into_pyobject(py)?.into_any())
    }

    #[pyo3(signature = (formula=None, solver=None))]
    fn ptdf<'py>(
        &self,
        py: Python<'py>,
        formula: Option<&str>,
        solver: Option<&str>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let opts = sensitivity_options(formula, solver)?;
        let view = IndexedNetwork::with_core(self.inner(), self.core());
        let m = calc_ptdf_lodf_with_options(&view, &opts).map_err(to_pyerr)?;
        coo_triplets(py, &m.ptdf)
    }

    #[pyo3(signature = (formula=None, solver=None))]
    fn lodf<'py>(
        &self,
        py: Python<'py>,
        formula: Option<&str>,
        solver: Option<&str>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let opts = sensitivity_options(formula, solver)?;
        let view = IndexedNetwork::with_core(self.inner(), self.core());
        let m = calc_ptdf_lodf_with_options(&view, &opts).map_err(to_pyerr)?;
        coo_triplets(py, &m.lodf)
    }

    /// Weighted Laplacian `L = -B` for the chosen formula.
    #[pyo3(signature = (formula=None))]
    fn weighted_laplacian<'py>(
        &self,
        py: Python<'py>,
        formula: Option<&str>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let mut l = self
            .dc_operators(formula.unwrap_or("series_susceptance"), false)?
            .calc_bus_susceptance_matrix();
        l.data_mut().iter_mut().for_each(|value| *value = -*value);
        coo_triplets(py, &l)
    }

    /// Transform this network's coordinates to the canonical GeoJSON layer.
    fn to_geo_layer_json(&self) -> PyResult<String> {
        Ok(self.inner().to_geo_layer().to_geojson())
    }

    /// Apply a geographic sidecar (any form `parse_geo` accepts) and return
    /// `(placed_network, report)`; this network is unchanged, matching
    /// `to_normalized` and the distribution equivalent. The placed copy drops
    /// the retained source text, so a same-format write re-serializes.
    #[pyo3(signature = (text, name_hint=None))]
    fn apply_geo_layer<'py>(
        &self,
        py: Python<'py>,
        text: &str,
        name_hint: Option<&str>,
    ) -> PyResult<(PyBalancedNetwork, Bound<'py, PyDict>)> {
        let parsed = powerio::GeoLayer::parse(text, name_hint).map_err(core_pyerr)?;
        let mut inner = self.inner().clone();
        let report = inner.apply_geo_layer(&parsed.layer);
        let mut diagnostics = self.diagnostics().to_vec();
        diagnostics.extend(parsed.diagnostics);
        Ok((
            case_from_parts(inner, diagnostics),
            geo_report_dict(py, &report)?,
        ))
    }

    /// Read `text` as a PSS/E contingency description file and bind every case
    /// to this network. See `resolve_contingencies` in the Python wrapper for
    /// the dict shape.
    fn resolve_contingencies<'py>(
        &self,
        py: Python<'py>,
        text: &str,
    ) -> PyResult<Bound<'py, PyDict>> {
        let parsed = powerio::ContingencySet::parse(text).map_err(core_pyerr)?;
        let resolution = parsed.set.resolve(self.inner());
        contingency_resolution_dict(py, &resolution, &parsed.diagnostics)
    }

    /// Expand the automatic specifications of `con_text` against this network
    /// and the subsystems of `sub_text`. Returns the expanded `.con` text and
    /// the notes from both readers followed by the expansion's own notes.
    fn expand_contingencies(
        &self,
        con_text: &str,
        sub_text: &str,
    ) -> PyResult<(String, Vec<PyDiagnostic>)> {
        let cases = powerio::ContingencySet::parse(con_text).map_err(core_pyerr)?;
        let subsystems = powerio::SubsystemSet::parse(sub_text).map_err(core_pyerr)?;
        let expanded = cases.set.expand(self.inner(), &subsystems.set);
        let notes: Vec<PyDiagnostic> = cases
            .diagnostics
            .iter()
            .chain(&subsystems.diagnostics)
            .chain(&expanded.diagnostics)
            .map(PyDiagnostic::from)
            .collect();
        Ok((expanded.set.to_con(), notes))
    }

    /// The bus numbers one named subsystem of `sub_text` selects over this
    /// network, in ascending order.
    fn select_subsystem_buses(&self, sub_text: &str, name: &str) -> PyResult<Vec<usize>> {
        let parsed = powerio::SubsystemSet::parse(sub_text).map_err(core_pyerr)?;
        let subsystem = parsed
            .set
            .get(name)
            .ok_or_else(|| PyValueError::new_err(format!("unknown subsystem {name:?}")))?;
        Ok(subsystem
            .select_buses(self.inner())
            .iter()
            .map(|bus| bus.0)
            .collect())
    }

    fn __repr__(&self) -> String {
        format!(
            "BalancedNetwork(name={:?}, n_buses={}, n_branches={}, n_generators={})",
            self.inner().name(),
            self.inner().buses().len(),
            self.inner().branches().len(),
            self.inner().generators().len()
        )
    }
}

/// Low-level handle around a parsed multiconductor distribution network in
/// wire coordinates (OpenDSS, PMD ENGINEERING JSON, BMOPF JSON). The
/// user-facing `powerio.dist.MulticonductorNetwork` wraps it.
#[pyclass(name = "_MulticonductorNetwork", module = "powerio._powerio", frozen)]
struct PyMulticonductorNetwork {
    /// The parsed module: the typed network plus retained source and the
    /// reader's findings. Same format writes echo the retained bytes; a
    /// handle built from a bare network writes canonically.
    module: powerio_core::PioModule<powerio_dist::MulticonductorNetwork>,
}

impl PyMulticonductorNetwork {
    fn inner(&self) -> &powerio_dist::MulticonductorNetwork {
        self.module.value()
    }

    fn from_module(module: powerio_core::PioModule<powerio_dist::MulticonductorNetwork>) -> Self {
        Self { module }
    }

    /// A derived handle: no retained source, so writes are canonical.
    fn from_network(net: powerio_dist::MulticonductorNetwork) -> Self {
        Self {
            module: powerio_core::PioModule::new(net),
        }
    }
}

#[pymethods]
impl PyMulticonductorNetwork {
    fn name(&self) -> Option<&str> {
        self.inner().name().as_deref()
    }

    /// Format the case was parsed from (`dss`, `pmd-json`, `pmd-math-json`,
    /// `bmopf-json`, `ravens-json`, `cim-dist`, `pandapower-json`); `None` for
    /// a network built in code.
    fn source_format(&self) -> Option<&'static str> {
        self.inner().source_format().map(|f| f.name())
    }

    /// System base frequency in hertz.
    fn base_frequency(&self) -> f64 {
        self.inner().base_frequency()
    }

    /// Transform this network's coordinates to the canonical GeoJSON layer.
    fn to_geo_layer_json(&self) -> PyResult<String> {
        Ok(powerio::dist_geo::to_dist_geo_layer(self.inner()).to_geojson())
    }

    /// Apply a geographic sidecar (any form `parse_geo` accepts) and return
    /// `(placed_network, report)`; this network is unchanged. The placed copy
    /// drops the retained source text, so a same-format write re-serializes.
    #[pyo3(signature = (text, name_hint=None))]
    fn apply_geo_layer<'py>(
        &self,
        py: Python<'py>,
        text: &str,
        name_hint: Option<&str>,
    ) -> PyResult<(PyMulticonductorNetwork, Bound<'py, PyDict>)> {
        let parsed = powerio::GeoLayer::parse(text, name_hint).map_err(core_pyerr)?;
        let mut net = self.inner().clone();
        let report = powerio::dist_geo::apply_dist_geo_layer(&mut net, &parsed.layer);
        *net.source_format_mut() = None;
        Ok((
            PyMulticonductorNetwork::from_network(net),
            geo_report_dict(py, &report)?,
        ))
    }

    fn n_buses(&self) -> usize {
        self.inner().buses().len()
    }

    fn n_lines(&self) -> usize {
        self.inner().lines().len()
    }

    fn n_line_codes(&self) -> usize {
        self.inner().line_codes().len()
    }

    fn n_switches(&self) -> usize {
        self.inner().switches().len()
    }

    fn n_transformers(&self) -> usize {
        self.inner().transformers().len()
    }

    fn n_loads(&self) -> usize {
        self.inner().loads().len()
    }

    fn n_generators(&self) -> usize {
        self.inner().generators().len()
    }

    fn n_ibrs(&self) -> usize {
        self.inner().ibrs().len()
    }

    fn n_control_profiles(&self) -> usize {
        self.inner().control_profiles().len()
    }

    fn n_shunts(&self) -> usize {
        self.inner().shunts().len()
    }

    fn n_capacitors(&self) -> usize {
        self.inner().capacitors().len()
    }

    fn n_voltage_sources(&self) -> usize {
        self.inner().sources().len()
    }

    fn n_untyped_objects(&self) -> usize {
        self.inner().untyped_objects().len()
    }

    // --- complete read-only tables ------------------------------------

    fn buses<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        dist_field_to_py(py, self.inner(), "buses")
    }

    fn line_codes<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        dist_field_to_py(py, self.inner(), "linecodes")
    }

    fn lines<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        dist_field_to_py(py, self.inner(), "lines")
    }

    fn switches<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        dist_field_to_py(py, self.inner(), "switches")
    }

    fn transformers<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        dist_field_to_py(py, self.inner(), "transformers")
    }

    fn loads<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        dist_field_to_py(py, self.inner(), "loads")
    }

    fn generators<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        dist_field_to_py(py, self.inner(), "generators")
    }

    fn ibrs<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        dist_field_to_py(py, self.inner(), "ibrs")
    }

    fn control_profiles<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        dist_field_to_py(py, self.inner(), "control_profiles")
    }

    fn shunts<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        dist_field_to_py(py, self.inner(), "shunts")
    }

    fn capacitors<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        dist_field_to_py(py, self.inner(), "capacitors")
    }

    fn voltage_sources<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        dist_field_to_py(py, self.inner(), "sources")
    }

    fn untyped_objects<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        dist_field_to_py(py, self.inner(), "untyped")
    }

    /// The collapsed bus and terminal graph projection as JSON.
    fn graph_json(&self) -> PyResult<String> {
        serde_json::to_string(&self.inner().to_graph())
            .map_err(|e| PowerIOError::new_err(format!("serializing graph JSON: {e}")))
    }

    fn __repr__(&self) -> String {
        format!(
            "MulticonductorNetwork(n_buses={}, n_lines={}, n_transformers={}, n_loads={})",
            self.inner().buses().len(),
            self.inner().lines().len(),
            self.inner().transformers().len(),
            self.inner().loads().len()
        )
    }
}

/// Convert a `serde_json::Value` to the equivalent Python object: an object
/// becomes `dict`, an array becomes `list`, a number becomes `int` when it
/// carries no fractional part and fits `i64`/`u64` and `float` otherwise, and
/// the rest map onto `bool`/`str`/`None` directly. Used for a diagnostic's
/// free form `details` map, the one place this binding hands back arbitrary
/// JSON rather than a fixed shape.
fn json_value_to_py<'py>(
    py: Python<'py>,
    value: &serde_json::Value,
) -> PyResult<Bound<'py, PyAny>> {
    use serde_json::Value as J;
    Ok(match value {
        J::Null => py.None().into_bound(py),
        J::Bool(b) => b.into_pyobject(py)?.to_owned().into_any(),
        J::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.into_pyobject(py)?.into_any()
            } else if let Some(u) = n.as_u64() {
                u.into_pyobject(py)?.into_any()
            } else {
                n.as_f64().unwrap_or(f64::NAN).into_pyobject(py)?.into_any()
            }
        }
        J::String(s) => s.into_pyobject(py)?.into_any(),
        J::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(json_value_to_py(py, item)?);
            }
            PyList::new(py, out)?.into_any()
        }
        J::Object(map) => json_map_to_py(py, map)?.into_any(),
    })
}

/// One table, serialized twice. JSON has no infinity: `spelled` writes a
/// nonfinite float as the network's `"Infinity"`, `"-Infinity"`, or `"NaN"`,
/// and `plain` writes it as `null`. A spelling that is `null` in `plain` was a
/// float and reaches Python as one; text that reads the same stays text.
struct TableJson {
    spelled: serde_json::Value,
    plain: serde_json::Value,
}

impl TableJson {
    /// Python exposes physical table rows, not the tagged IR record: each
    /// `{"type": tag, "value": row}` becomes its row.
    fn untag_rows(&mut self, tag: &str) {
        for value in [&mut self.spelled, &mut self.plain] {
            for row in value.as_array_mut().into_iter().flatten() {
                if row.get("type").and_then(serde_json::Value::as_str) == Some(tag) {
                    *row = row.get_mut("value").expect("tagged row body").take();
                }
            }
        }
    }

    fn into_py<'py>(self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        table_json_to_py(py, &self.spelled, &self.plain)
    }
}

/// Materialize only the requested table. Serializing the entire network both
/// scales with unrelated tables and exposes durable IR wrappers that are not
/// part of Python's physical row interface.
fn table_json<T: serde::Serialize + ?Sized>(table: &T) -> PyResult<TableJson> {
    Ok(TableJson {
        spelled: table
            .serialize(powerio_core::__implementation::nonfinite::NonFiniteSer(
                serde_json::value::Serializer,
            ))
            .map_err(serialize_pyerr)?,
        plain: serde_json::to_value(table).map_err(serialize_pyerr)?,
    })
}

/// [`json_value_to_py`] over the two serializations in a [`TableJson`].
fn table_json_to_py<'py>(
    py: Python<'py>,
    spelled: &serde_json::Value,
    plain: &serde_json::Value,
) -> PyResult<Bound<'py, PyAny>> {
    use powerio_core::__implementation::nonfinite::{INFINITY, NAN, NEG_INFINITY};
    use serde_json::Value as J;
    match (spelled, plain) {
        (J::String(text), J::Null) => {
            let value = match text.as_str() {
                INFINITY => f64::INFINITY,
                NEG_INFINITY => f64::NEG_INFINITY,
                NAN => f64::NAN,
                _ => return json_value_to_py(py, spelled),
            };
            Ok(value.into_pyobject(py)?.into_any())
        }
        (J::Array(items), J::Array(plain)) if items.len() == plain.len() => {
            let mut out = Vec::with_capacity(items.len());
            for (item, plain) in items.iter().zip(plain) {
                out.push(table_json_to_py(py, item, plain)?);
            }
            Ok(PyList::new(py, out)?.into_any())
        }
        (J::Object(map), J::Object(plain)) => {
            let dict = PyDict::new(py);
            for (key, value) in map {
                let item = match plain.get(key) {
                    Some(plain) => table_json_to_py(py, value, plain)?,
                    None => json_value_to_py(py, value)?,
                };
                dict.set_item(key, item)?;
            }
            Ok(dict.into_any())
        }
        _ => json_value_to_py(py, spelled),
    }
}

/// Return one balanced model field through that model's own serde surface.
fn balanced_field_to_py<'py>(
    py: Python<'py>,
    model: &BalancedNetwork,
    field: &str,
) -> PyResult<Bound<'py, PyAny>> {
    let mut table = match field {
        "static_var_compensators" => table_json(model.static_var_compensators()),
        "storage" => table_json(model.storage()),
        "hvdc" => table_json(model.hvdc()),
        "transformers_3w" => table_json(model.transformers_3w()),
        "areas" => table_json(model.areas()),
        _ => {
            return Err(PowerIOError::new_err(format!(
                "unknown balanced table {field:?}"
            )));
        }
    }?;
    // Partial three-winding transformers keep the same dictionary fields as
    // ordinary transformers even though their durable IR must fail closed in
    // older readers that do not implement per-winding status.
    if field == "transformers_3w" {
        table.untag_rows("powerio.PartialTransformer3W");
    }
    table.into_py(py)
}

/// Return one multiconductor model field through that model's own serde
/// surface.
fn dist_field_to_py<'py>(
    py: Python<'py>,
    model: &powerio_dist::MulticonductorNetwork,
    field: &str,
) -> PyResult<Bound<'py, PyAny>> {
    let mut table = match field {
        "buses" => table_json(model.buses()),
        "linecodes" => table_json(model.line_codes()),
        "lines" => table_json(model.lines()),
        "switches" => table_json(model.switches()),
        "transformers" => table_json(model.transformers()),
        "loads" => table_json(model.loads()),
        "generators" => table_json(model.generators()),
        "ibrs" => table_json(model.ibrs()),
        "control_profiles" => table_json(model.control_profiles()),
        "shunts" => table_json(model.shunts()),
        "capacitors" => table_json(model.capacitors()),
        "sources" => table_json(model.sources()),
        "untyped" => table_json(model.untyped_objects()),
        _ => {
            return Err(PowerIOError::new_err(format!(
                "unknown multiconductor table {field:?}"
            )));
        }
    }?;
    // A referenced source keeps every earth-referenced field and adds
    // `reference_terminal`, so `row["name"]` reads the same for both.
    if field == "sources" {
        table.untag_rows("powerio.ReferencedVoltageSource");
    }
    table.into_py(py)
}

/// [`json_value_to_py`] for a JSON object, kept separate so a diagnostic's
/// `details` getter can return `dict` directly instead of the wider `Any`.
fn json_map_to_py<'py>(
    py: Python<'py>,
    map: &serde_json::Map<String, serde_json::Value>,
) -> PyResult<Bound<'py, PyDict>> {
    let dict = PyDict::new(py);
    for (key, value) in map {
        dict.set_item(key, json_value_to_py(py, value)?)?;
    }
    Ok(dict)
}

/// One source byte range a diagnostic points at: the Python mirror of
/// `powerio_core::SourceSpan`. `source` is the source ID string, not the
/// bytes themselves; a caller resolves it against the owning module's
/// sources.
#[pyclass(name = "SourceSpan", module = "powerio._powerio", frozen, eq)]
#[derive(Clone, PartialEq)]
struct PySourceSpan {
    source: String,
    byte_start: u64,
    byte_end: u64,
}

#[pymethods]
impl PySourceSpan {
    #[getter]
    fn source(&self) -> &str {
        &self.source
    }

    #[getter]
    fn byte_start(&self) -> u64 {
        self.byte_start
    }

    #[getter]
    fn byte_end(&self) -> u64 {
        self.byte_end
    }

    fn __repr__(&self) -> String {
        format!(
            "SourceSpan(source={:?}, byte_start={}, byte_end={})",
            self.source, self.byte_start, self.byte_end
        )
    }
}

impl From<&powerio_core::SourceSpan> for PySourceSpan {
    fn from(span: &powerio_core::SourceSpan) -> Self {
        Self {
            source: span.source().as_str().to_owned(),
            byte_start: span.byte_start(),
            byte_end: span.byte_end(),
        }
    }
}

/// The result of `BalancedNetwork.merge_buses`: the merged network and what
/// the merge did.
#[pyclass(name = "_BusMerge", module = "powerio._powerio", frozen)]
struct PyBusMerge {
    merge: powerio_tx::BusMerge,
    /// The merged network as a handle, carrying the source's findings and
    /// the merge's.
    network: PyBalancedNetwork,
}

fn removal_reason(reason: powerio_tx::RemovalReason) -> &'static str {
    match reason {
        powerio_tx::RemovalReason::ZeroImpedance => "zero_impedance",
        powerio_tx::RemovalReason::ClosedSwitch => "closed_switch",
        powerio_tx::RemovalReason::Shorted => "shorted",
        _ => "other",
    }
}

fn removed_flow_dict<'py>(
    py: Python<'py>,
    flow: &powerio_tx::RemovedFlow,
) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("p_from", flow.p_from)?;
    let method = match flow.method {
        powerio_tx::RemovedFlowMethod::OutOfService => "out_of_service",
        powerio_tx::RemovedFlowMethod::Tree => "tree",
        powerio_tx::RemovedFlowMethod::Reactance => "reactance",
        powerio_tx::RemovedFlowMethod::MinimumNorm => "minimum_norm",
        _ => "other",
    };
    d.set_item("method", method)?;
    Ok(d)
}

#[pymethods]
impl PyBusMerge {
    /// The merged network.
    #[getter]
    fn network(&self) -> PyBalancedNetwork {
        PyBalancedNetwork {
            module: self.network.module.clone(),
            core: self.network.core.clone(),
        }
    }

    /// The rule, in words.
    #[getter]
    fn rule(&self) -> String {
        self.merge.rule.to_string()
    }

    /// Every merged bus to the bus that now carries it.
    #[getter]
    fn merged_buses(&self) -> HashMap<usize, usize> {
        self.merge
            .merged_buses
            .iter()
            .map(|(bus, survivor)| (bus.0, survivor.0))
            .collect()
    }

    /// Every group of two or more buses, as `{"survivor", "members"}`.
    #[getter]
    fn groups<'py>(&self, py: Python<'py>) -> PyResult<Vec<Bound<'py, PyDict>>> {
        self.merge
            .groups
            .iter()
            .map(|group| {
                let d = PyDict::new(py);
                d.set_item("survivor", group.survivor.0)?;
                let members: Vec<usize> = group.members.iter().map(|bus| bus.0).collect();
                d.set_item("members", members)?;
                Ok(d)
            })
            .collect()
    }

    /// Each removed branch with its source row, identity, endpoints,
    /// survivor, reason, status, impedance, charging, and ratings.
    #[getter]
    fn removed_branches<'py>(&self, py: Python<'py>) -> PyResult<Vec<Bound<'py, PyDict>>> {
        self.merge
            .removed_branches
            .iter()
            .map(|removed| {
                let d = PyDict::new(py);
                d.set_item("row", removed.row)?;
                d.set_item("id", &removed.identity)?;
                d.set_item("from_id", removed.from.0)?;
                d.set_item("to_id", removed.to.0)?;
                d.set_item("survivor", removed.survivor.0)?;
                d.set_item("reason", removal_reason(removed.reason))?;
                d.set_item("in_service", removed.in_service)?;
                d.set_item("r", removed.r)?;
                d.set_item("x", removed.x)?;
                d.set_item("b", removed.b)?;
                d.set_item("rate_a", removed.rate_a)?;
                d.set_item("rate_b", removed.rate_b)?;
                d.set_item("rate_c", removed.rate_c)?;
                Ok(d)
            })
            .collect()
    }

    /// Each removed switch with its source row, identity, endpoints,
    /// survivor, reason, state, and thermal rating.
    #[getter]
    fn removed_switches<'py>(&self, py: Python<'py>) -> PyResult<Vec<Bound<'py, PyDict>>> {
        self.merge
            .removed_switches
            .iter()
            .map(|removed| {
                let d = PyDict::new(py);
                d.set_item("row", removed.row)?;
                d.set_item("id", &removed.identity)?;
                d.set_item("from_id", removed.from.0)?;
                d.set_item("to_id", removed.to.0)?;
                d.set_item("survivor", removed.survivor.0)?;
                d.set_item("reason", removal_reason(removed.reason))?;
                d.set_item("closed", removed.closed)?;
                d.set_item("thermal_rating", removed.thermal_rating)?;
                Ok(d)
            })
            .collect()
    }

    /// For each source branch row, its merged row or `None`.
    #[getter]
    fn branch_rows(&self) -> Vec<Option<usize>> {
        self.merge.branch_rows.clone()
    }

    /// For each source switch row, its merged row or `None`.
    #[getter]
    fn switch_rows(&self) -> Vec<Option<usize>> {
        self.merge.switch_rows.clone()
    }

    /// Rows of the merged shunt table that hold removed branches' equivalent admittances.
    #[getter]
    fn charging_shunts(&self) -> Vec<usize> {
        self.merge.charging_shunts.clone()
    }

    /// The merge's own findings.
    #[getter]
    fn diagnostics(&self) -> Vec<PyDiagnostic> {
        self.merge
            .diagnostics
            .iter()
            .map(PyDiagnostic::from)
            .collect()
    }

    /// The bus that carries `bus` in the merged network.
    fn survivor(&self, bus: usize) -> usize {
        self.merge.survivor(powerio_tx::BusId(bus)).0
    }

    /// Recover the active power on every removed element from a merged
    /// solution, in the network's units.
    #[pyo3(signature = (branch_p_from, branch_p_to, *, generator_p=None, transformer_3w_p=None))]
    fn calc_removed_flows<'py>(
        &self,
        py: Python<'py>,
        branch_p_from: Vec<f64>,
        branch_p_to: Vec<f64>,
        generator_p: Option<Vec<f64>>,
        transformer_3w_p: Option<Vec<[f64; 3]>>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let windings = transformer_3w_p.unwrap_or_default();
        let mut flows = powerio_tx::MergedFlows::new(&branch_p_from, &branch_p_to)
            .with_transformer_3w_p(&windings);
        if let Some(generator_p) = generator_p.as_deref() {
            flows = flows.with_generator_p(generator_p);
        }
        let recovered = self.merge.calc_removed_flows(&flows).map_err(core_pyerr)?;
        let d = PyDict::new(py);
        let branches = recovered
            .branches
            .iter()
            .map(|flow| removed_flow_dict(py, flow))
            .collect::<PyResult<Vec<_>>>()?;
        let switches = recovered
            .switches
            .iter()
            .map(|flow| removed_flow_dict(py, flow))
            .collect::<PyResult<Vec<_>>>()?;
        d.set_item("branches", branches)?;
        d.set_item("switches", switches)?;
        let diagnostics: Vec<PyDiagnostic> = recovered
            .diagnostics
            .iter()
            .map(PyDiagnostic::from)
            .collect();
        d.set_item("diagnostics", diagnostics)?;
        Ok(d)
    }

    fn __repr__(&self) -> String {
        format!(
            "BusMerge(rule={:?}, merged_buses={}, removed_branches={}, removed_switches={})",
            self.merge.rule.to_string(),
            self.merge.merged_buses.len(),
            self.merge.removed_branches.len(),
            self.merge.removed_switches.len()
        )
    }
}

/// One coded, user facing finding from a parse, read, transform, or write
/// pass: the Python mirror of `powerio_core::Diagnostic`. Every module
/// carries a list of these; `PioModule.diagnostics` returns them natively
/// instead of the `diagnostics_json` string form.
#[pyclass(name = "Diagnostic", module = "powerio._powerio", frozen, eq)]
#[derive(PartialEq)]
struct PyDiagnostic {
    code: String,
    severity: String,
    message: String,
    id: Option<String>,
    target: Option<String>,
    suggested_action: Option<String>,
    related: Vec<String>,
    spans: Vec<PySourceSpan>,
    details: serde_json::Map<String, serde_json::Value>,
}

#[pymethods]
impl PyDiagnostic {
    #[getter]
    fn code(&self) -> &str {
        &self.code
    }

    /// `"error"`, `"warning"`, `"remark"`, or `"note"`.
    #[getter]
    fn severity(&self) -> &str {
        &self.severity
    }

    #[getter]
    fn message(&self) -> &str {
        &self.message
    }

    #[getter]
    fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    #[getter]
    fn target(&self) -> Option<&str> {
        self.target.as_deref()
    }

    #[getter]
    fn suggested_action(&self) -> Option<&str> {
        self.suggested_action.as_deref()
    }

    #[getter]
    fn related(&self) -> Vec<String> {
        self.related.clone()
    }

    #[getter]
    fn spans(&self) -> Vec<PySourceSpan> {
        self.spans.clone()
    }

    /// Free form structured detail, or `None` when the finding carries none.
    #[getter]
    fn details<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyDict>>> {
        if self.details.is_empty() {
            return Ok(None);
        }
        Ok(Some(json_map_to_py(py, &self.details)?))
    }

    fn __repr__(&self) -> String {
        format!(
            "Diagnostic(code={:?}, severity={:?}, message={:?})",
            self.code, self.severity, self.message
        )
    }

    fn __str__(&self) -> String {
        format!(
            "{} {}: {}",
            self.severity.to_ascii_uppercase(),
            self.code,
            self.message
        )
    }
}

impl From<&powerio_core::Diagnostic> for PyDiagnostic {
    fn from(diagnostic: &powerio_core::Diagnostic) -> Self {
        Self {
            code: diagnostic.code().to_owned(),
            severity: diagnostic.severity().as_str().to_owned(),
            message: diagnostic.message().to_owned(),
            id: diagnostic.id().map(|id| id.as_str().to_owned()),
            target: diagnostic.target().map(str::to_owned),
            suggested_action: diagnostic.suggested_action().map(str::to_owned),
            related: diagnostic
                .related()
                .iter()
                .map(|id| id.as_str().to_owned())
                .collect(),
            spans: diagnostic.spans().iter().map(PySourceSpan::from).collect(),
            details: diagnostic.details().clone(),
        }
    }
}

/// Release and schema identity for this build.
///
/// The wheel embeds the Rust core directly, so there is no C ABI integer.
#[pyfunction]
fn versions_json() -> PyResult<String> {
    let doc = serde_json::json!({
        powerio::version::VERSION_KEY: powerio::VERSION,
        "bmopf_schema": powerio_dist_bmopf_schema(),
        "powerio_ir": {
            "schema": powerio::IR_SCHEMA_NAME,
            "version": powerio::IR_VERSION,
        },
    });
    serde_json::to_string(&doc).map_err(serialize_pyerr)
}

fn powerio_dist_bmopf_schema() -> &'static str {
    powerio_dist::BMOPF_SCHEMA_ID
}

#[pyclass(name = "ComponentId", module = "powerio._powerio", frozen, eq, hash)]
#[derive(Clone, PartialEq, Eq, Hash)]
struct PyComponentId {
    inner: powerio_core::ComponentId,
}

#[pymethods]
impl PyComponentId {
    #[new]
    fn new(component_type: &str, local_id: &str) -> PyResult<Self> {
        powerio_core::ComponentId::new(component_type, local_id)
            .map(|inner| Self { inner })
            .map_err(|error| core_error_pyerr(&error))
    }

    #[getter]
    fn component_type(&self) -> &str {
        self.inner.component_type()
    }

    #[getter]
    fn local_id(&self) -> &str {
        self.inner.local_id()
    }

    fn __str__(&self) -> String {
        self.inner.to_string()
    }

    fn __repr__(&self) -> String {
        format!(
            "ComponentId(component_type={:?}, local_id={:?})",
            self.inner.component_type(),
            self.inner.local_id()
        )
    }
}

macro_rules! scuc_scalar_record {
    ($py_type:ident, $python_name:literal, $rust_type:path, { $($field:ident: $field_type:ty),+ $(,)? }) => {
        #[pyclass(
            name = $python_name,
            module = "powerio._powerio",
            frozen
        )]
        #[derive(Clone)]
        struct $py_type {
            inner: $rust_type,
        }

        #[pymethods]
        impl $py_type {
            $(
                #[getter]
                fn $field(&self) -> $field_type {
                    self.inner.$field
                }
            )+
        }

        impl From<&$rust_type> for $py_type {
            fn from(value: &$rust_type) -> Self {
                Self { inner: value.clone() }
            }
        }
    };
}

scuc_scalar_record!(
    PyScucStartupCostAdjustment,
    "ScucStartupCostAdjustment",
    powerio_prob::ScucStartupCostAdjustment,
    { cost: f64, maximum_down_time: f64 }
);
scuc_scalar_record!(
    PyScucStartupLimit,
    "ScucStartupLimit",
    powerio_prob::ScucStartupLimit,
    { start_time: f64, end_time: f64, maximum_startups: u64 }
);
scuc_scalar_record!(
    PyScucEnergyRequirement,
    "ScucEnergyRequirement",
    powerio_prob::ScucEnergyRequirement,
    { start_time: f64, end_time: f64, energy: f64 }
);
scuc_scalar_record!(
    PyScucInitialCommitment,
    "ScucInitialCommitment",
    powerio_prob::ScucInitialCommitment,
    { accumulated_up_time: f64, accumulated_down_time: f64 }
);
scuc_scalar_record!(
    PyScucRampLimits,
    "ScucRampLimits",
    powerio_prob::ScucRampLimits,
    { up: f64, down: f64, startup: f64, shutdown: f64 }
);
scuc_scalar_record!(
    PyScucReserveLimits,
    "ScucReserveLimits",
    powerio_prob::ScucReserveLimits,
    {
        regulation_up: f64,
        regulation_down: f64,
        synchronized: f64,
        nonsynchronized: f64,
        ramping_up_online: f64,
        ramping_down_online: f64,
        ramping_up_offline: f64,
        ramping_down_offline: f64
    }
);
scuc_scalar_record!(
    PyScucEnergyCostBlock,
    "ScucEnergyCostBlock",
    powerio_prob::ScucEnergyCostBlock,
    { marginal_cost: f64, block_size: f64 }
);
scuc_scalar_record!(
    PyScucReserveCosts,
    "ScucReserveCosts",
    powerio_prob::ScucReserveCosts,
    {
        regulation_up: f64,
        regulation_down: f64,
        synchronized: f64,
        nonsynchronized: f64,
        ramping_up_online: f64,
        ramping_down_online: f64,
        ramping_up_offline: f64,
        ramping_down_offline: f64,
        reactive_up: f64,
        reactive_down: f64
    }
);
scuc_scalar_record!(
    PyScucViolationCosts,
    "ScucViolationCosts",
    powerio_prob::ScucViolationCosts,
    {
        active_power_balance: f64,
        reactive_power_balance: f64,
        branch_thermal_limit: f64,
        energy_requirement: f64
    }
);

#[pyclass(name = "ScucReactiveCapability", module = "powerio._powerio", frozen)]
#[derive(Clone)]
struct PyScucReactiveCapability {
    kind: &'static str,
    reactive_power_at_zero_active_power: Option<f64>,
    reactive_power_at_zero_active_power_min: Option<f64>,
    reactive_power_at_zero_active_power_max: Option<f64>,
    slope: Option<f64>,
    slope_min: Option<f64>,
    slope_max: Option<f64>,
}

#[pymethods]
impl PyScucReactiveCapability {
    #[getter]
    fn kind(&self) -> &'static str {
        self.kind
    }

    #[getter]
    fn reactive_power_at_zero_active_power(&self) -> Option<f64> {
        self.reactive_power_at_zero_active_power
    }

    #[getter]
    fn reactive_power_at_zero_active_power_min(&self) -> Option<f64> {
        self.reactive_power_at_zero_active_power_min
    }

    #[getter]
    fn reactive_power_at_zero_active_power_max(&self) -> Option<f64> {
        self.reactive_power_at_zero_active_power_max
    }

    #[getter]
    fn slope(&self) -> Option<f64> {
        self.slope
    }

    #[getter]
    fn slope_min(&self) -> Option<f64> {
        self.slope_min
    }

    #[getter]
    fn slope_max(&self) -> Option<f64> {
        self.slope_max
    }
}

impl From<&powerio_prob::ScucReactiveCapability> for PyScucReactiveCapability {
    fn from(value: &powerio_prob::ScucReactiveCapability) -> Self {
        use powerio_prob::ScucReactiveCapability::{Bounded, Linear, None};
        match value {
            None => Self {
                kind: "none",
                reactive_power_at_zero_active_power: std::option::Option::None,
                reactive_power_at_zero_active_power_min: std::option::Option::None,
                reactive_power_at_zero_active_power_max: std::option::Option::None,
                slope: std::option::Option::None,
                slope_min: std::option::Option::None,
                slope_max: std::option::Option::None,
            },
            Linear {
                reactive_power_at_zero_active_power,
                slope,
            } => Self {
                kind: "linear",
                reactive_power_at_zero_active_power: Some(*reactive_power_at_zero_active_power),
                reactive_power_at_zero_active_power_min: std::option::Option::None,
                reactive_power_at_zero_active_power_max: std::option::Option::None,
                slope: Some(*slope),
                slope_min: std::option::Option::None,
                slope_max: std::option::Option::None,
            },
            Bounded {
                reactive_power_at_zero_active_power_min,
                reactive_power_at_zero_active_power_max,
                slope_min,
                slope_max,
            } => Self {
                kind: "bounded",
                reactive_power_at_zero_active_power: std::option::Option::None,
                reactive_power_at_zero_active_power_min: Some(
                    *reactive_power_at_zero_active_power_min,
                ),
                reactive_power_at_zero_active_power_max: Some(
                    *reactive_power_at_zero_active_power_max,
                ),
                slope: std::option::Option::None,
                slope_min: Some(*slope_min),
                slope_max: Some(*slope_max),
            },
            _ => Self {
                kind: "unknown",
                reactive_power_at_zero_active_power: std::option::Option::None,
                reactive_power_at_zero_active_power_min: std::option::Option::None,
                reactive_power_at_zero_active_power_max: std::option::Option::None,
                slope: std::option::Option::None,
                slope_min: std::option::Option::None,
                slope_max: std::option::Option::None,
            },
        }
    }
}

#[pyclass(name = "ScucDevicePeriod", module = "powerio._powerio", frozen)]
#[derive(Clone)]
struct PyScucDevicePeriod {
    inner: powerio_prob::ScucDevicePeriod,
}

#[pymethods]
impl PyScucDevicePeriod {
    #[getter]
    fn on_status_min(&self) -> bool {
        self.inner.on_status_min
    }

    #[getter]
    fn on_status_max(&self) -> bool {
        self.inner.on_status_max
    }

    #[getter]
    fn active_power_min(&self) -> f64 {
        self.inner.active_power_min
    }

    #[getter]
    fn active_power_max(&self) -> f64 {
        self.inner.active_power_max
    }

    #[getter]
    fn reactive_power_min(&self) -> f64 {
        self.inner.reactive_power_min
    }

    #[getter]
    fn reactive_power_max(&self) -> f64 {
        self.inner.reactive_power_max
    }

    #[getter]
    fn energy_cost_blocks<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(
            py,
            self.inner
                .energy_cost_blocks
                .iter()
                .map(PyScucEnergyCostBlock::from),
        )
    }

    #[getter]
    fn reserve_costs(&self) -> PyScucReserveCosts {
        PyScucReserveCosts::from(&self.inner.reserve_costs)
    }
}

impl From<&powerio_prob::ScucDevicePeriod> for PyScucDevicePeriod {
    fn from(value: &powerio_prob::ScucDevicePeriod) -> Self {
        Self {
            inner: value.clone(),
        }
    }
}

#[pyclass(name = "ScucDevice", module = "powerio._powerio", frozen)]
#[derive(Clone)]
struct PyScucDevice {
    inner: powerio_prob::ScucDevice,
}

#[pymethods]
impl PyScucDevice {
    #[getter]
    fn id(&self) -> PyComponentId {
        PyComponentId {
            inner: self.inner.id.clone(),
        }
    }

    #[getter]
    fn kind(&self) -> &'static str {
        match self.inner.kind {
            powerio_prob::ScucDeviceKind::Producer => "producer",
            powerio_prob::ScucDeviceKind::Consumer => "consumer",
            _ => "unknown",
        }
    }

    #[getter]
    fn on_cost(&self) -> f64 {
        self.inner.on_cost
    }

    #[getter]
    fn startup_cost(&self) -> f64 {
        self.inner.startup_cost
    }

    #[getter]
    fn startup_cost_adjustments<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(
            py,
            self.inner
                .startup_cost_adjustments
                .iter()
                .map(PyScucStartupCostAdjustment::from),
        )
    }

    #[getter]
    fn shutdown_cost(&self) -> f64 {
        self.inner.shutdown_cost
    }

    #[getter]
    fn startup_limits<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(
            py,
            self.inner
                .startup_limits
                .iter()
                .map(PyScucStartupLimit::from),
        )
    }

    #[getter]
    fn energy_upper_bounds<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(
            py,
            self.inner
                .energy_upper_bounds
                .iter()
                .map(PyScucEnergyRequirement::from),
        )
    }

    #[getter]
    fn energy_lower_bounds<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(
            py,
            self.inner
                .energy_lower_bounds
                .iter()
                .map(PyScucEnergyRequirement::from),
        )
    }

    #[getter]
    fn minimum_up_time(&self) -> f64 {
        self.inner.minimum_up_time
    }

    #[getter]
    fn minimum_down_time(&self) -> f64 {
        self.inner.minimum_down_time
    }

    #[getter]
    fn ramp_limits(&self) -> PyScucRampLimits {
        PyScucRampLimits::from(&self.inner.ramp_limits)
    }

    #[getter]
    fn reserve_limits(&self) -> PyScucReserveLimits {
        PyScucReserveLimits::from(&self.inner.reserve_limits)
    }

    #[getter]
    fn initial_on_status(&self) -> bool {
        self.inner.initial_on_status
    }

    #[getter]
    fn initial_commitment(&self) -> PyScucInitialCommitment {
        PyScucInitialCommitment::from(&self.inner.initial_commitment)
    }

    #[getter]
    fn reactive_capability(&self) -> PyScucReactiveCapability {
        PyScucReactiveCapability::from(&self.inner.reactive_capability)
    }

    #[getter]
    fn periods<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(py, self.inner.periods.iter().map(PyScucDevicePeriod::from))
    }
}

impl From<&powerio_prob::ScucDevice> for PyScucDevice {
    fn from(value: &powerio_prob::ScucDevice) -> Self {
        Self {
            inner: value.clone(),
        }
    }
}

#[pyclass(name = "ScucShunt", module = "powerio._powerio", frozen)]
#[derive(Clone)]
struct PyScucShunt {
    inner: powerio_prob::ScucShunt,
}

#[pymethods]
impl PyScucShunt {
    #[getter]
    fn id(&self) -> PyComponentId {
        PyComponentId {
            inner: self.inner.id.clone(),
        }
    }

    #[getter]
    fn conductance_per_step(&self) -> f64 {
        self.inner.conductance_per_step
    }

    #[getter]
    fn susceptance_per_step(&self) -> f64 {
        self.inner.susceptance_per_step
    }

    #[getter]
    fn step_min(&self) -> i64 {
        self.inner.step_min
    }

    #[getter]
    fn step_max(&self) -> i64 {
        self.inner.step_max
    }

    #[getter]
    fn initial_step(&self) -> i64 {
        self.inner.initial_step
    }
}

impl From<&powerio_prob::ScucShunt> for PyScucShunt {
    fn from(value: &powerio_prob::ScucShunt) -> Self {
        Self {
            inner: value.clone(),
        }
    }
}

#[pyclass(name = "ScucBranchSwitchingCost", module = "powerio._powerio", frozen)]
#[derive(Clone)]
struct PyScucBranchSwitchingCost {
    inner: powerio_prob::ScucBranchSwitchingCost,
}

#[pymethods]
impl PyScucBranchSwitchingCost {
    #[getter]
    fn id(&self) -> PyComponentId {
        PyComponentId {
            inner: self.inner.id.clone(),
        }
    }

    #[getter]
    fn connection_cost(&self) -> f64 {
        self.inner.connection_cost
    }

    #[getter]
    fn disconnection_cost(&self) -> f64 {
        self.inner.disconnection_cost
    }
}

impl From<&powerio_prob::ScucBranchSwitchingCost> for PyScucBranchSwitchingCost {
    fn from(value: &powerio_prob::ScucBranchSwitchingCost) -> Self {
        Self {
            inner: value.clone(),
        }
    }
}

#[pyclass(name = "ScucTransformerControl", module = "powerio._powerio", frozen)]
#[derive(Clone)]
struct PyScucTransformerControl {
    inner: powerio_prob::ScucTransformerControl,
}

#[pymethods]
impl PyScucTransformerControl {
    #[getter]
    fn id(&self) -> PyComponentId {
        PyComponentId {
            inner: self.inner.id.clone(),
        }
    }

    #[getter]
    fn tap_ratio_min(&self) -> f64 {
        self.inner.tap_ratio_min
    }

    #[getter]
    fn tap_ratio_max(&self) -> f64 {
        self.inner.tap_ratio_max
    }

    #[getter]
    fn phase_shift_min(&self) -> f64 {
        self.inner.phase_shift_min
    }

    #[getter]
    fn phase_shift_max(&self) -> f64 {
        self.inner.phase_shift_max
    }
}

impl From<&powerio_prob::ScucTransformerControl> for PyScucTransformerControl {
    fn from(value: &powerio_prob::ScucTransformerControl) -> Self {
        Self {
            inner: value.clone(),
        }
    }
}

fn component_id_tuple<'py>(
    py: Python<'py>,
    ids: &[powerio_core::ComponentId],
) -> PyResult<Bound<'py, PyTuple>> {
    PyTuple::new(py, ids.iter().map(|id| PyComponentId { inner: id.clone() }))
}

fn f64_tuple<'py>(py: Python<'py>, values: &[f64]) -> PyResult<Bound<'py, PyTuple>> {
    PyTuple::new(py, values.iter().copied())
}

fn nested_f64_tuple<'py>(py: Python<'py>, values: &[Vec<f64>]) -> PyResult<Bound<'py, PyTuple>> {
    let rows = values
        .iter()
        .map(|row| f64_tuple(py, row).map(Bound::unbind))
        .collect::<PyResult<Vec<_>>>()?;
    PyTuple::new(py, rows)
}

fn nested_i64_tuple<'py>(py: Python<'py>, values: &[Vec<i64>]) -> PyResult<Bound<'py, PyTuple>> {
    let rows = values
        .iter()
        .map(|row| PyTuple::new(py, row.iter().copied()).map(Bound::unbind))
        .collect::<PyResult<Vec<_>>>()?;
    PyTuple::new(py, rows)
}

fn nested_bool_tuple<'py>(py: Python<'py>, values: &[Vec<bool>]) -> PyResult<Bound<'py, PyTuple>> {
    let rows = values
        .iter()
        .map(|row| PyTuple::new(py, row.iter().copied()).map(Bound::unbind))
        .collect::<PyResult<Vec<_>>>()?;
    PyTuple::new(py, rows)
}

#[pyclass(name = "ScucActiveReserveZone", module = "powerio._powerio", frozen)]
#[derive(Clone)]
struct PyScucActiveReserveZone {
    inner: powerio_prob::ScucActiveReserveZone,
}

#[pymethods]
impl PyScucActiveReserveZone {
    #[getter]
    fn id(&self) -> PyComponentId {
        PyComponentId {
            inner: self.inner.id.clone(),
        }
    }

    #[getter]
    fn buses<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        component_id_tuple(py, &self.inner.buses)
    }

    #[getter]
    fn regulation_up_requirement_fraction(&self) -> f64 {
        self.inner.regulation_up_requirement_fraction
    }

    #[getter]
    fn regulation_down_requirement_fraction(&self) -> f64 {
        self.inner.regulation_down_requirement_fraction
    }

    #[getter]
    fn synchronized_requirement_fraction(&self) -> f64 {
        self.inner.synchronized_requirement_fraction
    }

    #[getter]
    fn nonsynchronized_requirement_fraction(&self) -> f64 {
        self.inner.nonsynchronized_requirement_fraction
    }

    #[getter]
    fn ramping_up_requirement<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        f64_tuple(py, &self.inner.ramping_up_requirement)
    }

    #[getter]
    fn ramping_down_requirement<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        f64_tuple(py, &self.inner.ramping_down_requirement)
    }

    #[getter]
    fn regulation_up_violation_cost(&self) -> f64 {
        self.inner.regulation_up_violation_cost
    }

    #[getter]
    fn regulation_down_violation_cost(&self) -> f64 {
        self.inner.regulation_down_violation_cost
    }

    #[getter]
    fn synchronized_violation_cost(&self) -> f64 {
        self.inner.synchronized_violation_cost
    }

    #[getter]
    fn nonsynchronized_violation_cost(&self) -> f64 {
        self.inner.nonsynchronized_violation_cost
    }

    #[getter]
    fn ramping_up_violation_cost(&self) -> f64 {
        self.inner.ramping_up_violation_cost
    }

    #[getter]
    fn ramping_down_violation_cost(&self) -> f64 {
        self.inner.ramping_down_violation_cost
    }
}

impl From<&powerio_prob::ScucActiveReserveZone> for PyScucActiveReserveZone {
    fn from(value: &powerio_prob::ScucActiveReserveZone) -> Self {
        Self {
            inner: value.clone(),
        }
    }
}

#[pyclass(name = "ScucReactiveReserveZone", module = "powerio._powerio", frozen)]
#[derive(Clone)]
struct PyScucReactiveReserveZone {
    inner: powerio_prob::ScucReactiveReserveZone,
}

#[pymethods]
impl PyScucReactiveReserveZone {
    #[getter]
    fn id(&self) -> PyComponentId {
        PyComponentId {
            inner: self.inner.id.clone(),
        }
    }

    #[getter]
    fn buses<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        component_id_tuple(py, &self.inner.buses)
    }

    #[getter]
    fn reactive_up_requirement<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        f64_tuple(py, &self.inner.reactive_up_requirement)
    }

    #[getter]
    fn reactive_down_requirement<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        f64_tuple(py, &self.inner.reactive_down_requirement)
    }

    #[getter]
    fn reactive_up_violation_cost(&self) -> f64 {
        self.inner.reactive_up_violation_cost
    }

    #[getter]
    fn reactive_down_violation_cost(&self) -> f64 {
        self.inner.reactive_down_violation_cost
    }
}

impl From<&powerio_prob::ScucReactiveReserveZone> for PyScucReactiveReserveZone {
    fn from(value: &powerio_prob::ScucReactiveReserveZone) -> Self {
        Self {
            inner: value.clone(),
        }
    }
}

#[pyclass(name = "ScucContingency", module = "powerio._powerio", frozen)]
#[derive(Clone)]
struct PyScucContingency {
    inner: powerio_prob::ScucContingency,
}

#[pymethods]
impl PyScucContingency {
    #[getter]
    fn id(&self) -> PyComponentId {
        PyComponentId {
            inner: self.inner.id.clone(),
        }
    }

    #[getter]
    fn components<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        component_id_tuple(py, &self.inner.components)
    }
}

impl From<&powerio_prob::ScucContingency> for PyScucContingency {
    fn from(value: &powerio_prob::ScucContingency) -> Self {
        Self {
            inner: value.clone(),
        }
    }
}

#[pyclass(name = "ScucInputs", module = "powerio._powerio", frozen)]
#[derive(Clone)]
struct PyScucInputs {
    inner: powerio_prob::ScucInputs,
}

#[pymethods]
impl PyScucInputs {
    #[getter]
    fn interval_durations<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        f64_tuple(py, &self.inner.interval_durations)
    }

    #[getter]
    fn devices<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(py, self.inner.devices.iter().map(PyScucDevice::from))
    }

    #[getter]
    fn shunts<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(py, self.inner.shunts.iter().map(PyScucShunt::from))
    }

    #[getter]
    fn branch_switching_costs<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(
            py,
            self.inner
                .branch_switching_costs
                .iter()
                .map(PyScucBranchSwitchingCost::from),
        )
    }

    #[getter]
    fn transformer_controls<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(
            py,
            self.inner
                .transformer_controls
                .iter()
                .map(PyScucTransformerControl::from),
        )
    }

    #[getter]
    fn active_reserve_zones<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(
            py,
            self.inner
                .active_reserve_zones
                .iter()
                .map(PyScucActiveReserveZone::from),
        )
    }

    #[getter]
    fn reactive_reserve_zones<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(
            py,
            self.inner
                .reactive_reserve_zones
                .iter()
                .map(PyScucReactiveReserveZone::from),
        )
    }

    #[getter]
    fn contingencies<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(
            py,
            self.inner.contingencies.iter().map(PyScucContingency::from),
        )
    }

    #[getter]
    fn violation_costs(&self) -> PyScucViolationCosts {
        PyScucViolationCosts::from(&self.inner.violation_costs)
    }
}

#[pyclass(name = "Residuals", module = "powerio._powerio", frozen)]
#[derive(Clone, Copy)]
struct PyResiduals {
    inner: powerio_prob::Residuals,
}

#[pymethods]
impl PyResiduals {
    #[getter]
    fn max_active_power_mismatch(&self) -> Option<f64> {
        self.inner.max_active_power_mismatch
    }

    #[getter]
    fn max_reactive_power_mismatch(&self) -> Option<f64> {
        self.inner.max_reactive_power_mismatch
    }
}

#[pyclass(name = "ScucNetworkOutputs", module = "powerio._powerio", frozen)]
#[derive(Clone)]
struct PyScucNetworkOutputs {
    inner: powerio_prob::ScucNetworkOutputs,
}

macro_rules! nested_output_methods {
    ($py_type:ident, $($field:ident => $convert:ident),+ $(,)?) => {
        #[pymethods]
        impl $py_type {
            $(
                #[getter]
                fn $field<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
                    $convert(py, &self.inner.$field)
                }
            )+
        }
    };
}

nested_output_methods!(
    PyScucNetworkOutputs,
    bus_vm => nested_f64_tuple,
    bus_va => nested_f64_tuple,
    shunt_step => nested_i64_tuple,
    ac_line_on_status => nested_bool_tuple,
    transformer_tm => nested_f64_tuple,
    transformer_ta => nested_f64_tuple,
    transformer_on_status => nested_bool_tuple,
    dc_line_pdc_fr => nested_f64_tuple,
    dc_line_qdc_fr => nested_f64_tuple,
    dc_line_qdc_to => nested_f64_tuple,
);

#[pyclass(name = "ScucDeviceOutputs", module = "powerio._powerio", frozen)]
#[derive(Clone)]
struct PyScucDeviceOutputs {
    inner: powerio_prob::ScucDeviceOutputs,
}

nested_output_methods!(
    PyScucDeviceOutputs,
    on_status => nested_bool_tuple,
    startup_status => nested_bool_tuple,
    shutdown_status => nested_bool_tuple,
    p_on => nested_f64_tuple,
    q => nested_f64_tuple,
    p_reg_res_up => nested_f64_tuple,
    p_reg_res_down => nested_f64_tuple,
    p_syn_res => nested_f64_tuple,
    p_nsyn_res => nested_f64_tuple,
    p_ramp_res_up_online => nested_f64_tuple,
    p_ramp_res_up_offline => nested_f64_tuple,
    p_ramp_res_down_online => nested_f64_tuple,
    p_ramp_res_down_offline => nested_f64_tuple,
    q_res_up => nested_f64_tuple,
    q_res_down => nested_f64_tuple,
);

#[pyclass(name = "ActivePower", module = "powerio._powerio", frozen)]
#[derive(Clone, Copy)]
struct PyActivePower {
    inner: powerio_prob::ActivePower,
}

#[pymethods]
impl PyActivePower {
    #[staticmethod]
    fn watts(value: f64) -> Self {
        Self {
            inner: powerio_prob::ActivePower::from_watts(value),
        }
    }

    #[staticmethod]
    fn megawatts(value: f64) -> Self {
        Self {
            inner: powerio_prob::ActivePower::from_megawatts(value),
        }
    }

    #[getter]
    fn value(&self) -> f64 {
        self.inner.value()
    }

    #[getter]
    fn unit(&self) -> &'static str {
        match self.inner.unit() {
            powerio_prob::ActivePowerUnit::Watts => "watts",
            powerio_prob::ActivePowerUnit::Megawatts => "megawatts",
            _ => "unknown",
        }
    }

    fn __repr__(&self) -> String {
        format!("ActivePower.{}({:?})", self.unit(), self.value())
    }
}

#[pyclass(name = "ReactivePower", module = "powerio._powerio", frozen)]
#[derive(Clone, Copy)]
struct PyReactivePower {
    inner: powerio_prob::ReactivePower,
}

#[pymethods]
impl PyReactivePower {
    #[staticmethod]
    fn vars(value: f64) -> Self {
        Self {
            inner: powerio_prob::ReactivePower::from_vars(value),
        }
    }

    #[staticmethod]
    fn megavars(value: f64) -> Self {
        Self {
            inner: powerio_prob::ReactivePower::from_megavars(value),
        }
    }

    #[getter]
    fn value(&self) -> f64 {
        self.inner.value()
    }

    #[getter]
    fn unit(&self) -> &'static str {
        match self.inner.unit() {
            powerio_prob::ReactivePowerUnit::Vars => "vars",
            powerio_prob::ReactivePowerUnit::Megavars => "megavars",
            _ => "unknown",
        }
    }

    fn __repr__(&self) -> String {
        format!("ReactivePower.{}({:?})", self.unit(), self.value())
    }
}

#[pyclass(name = "ApparentPower", module = "powerio._powerio", frozen)]
#[derive(Clone, Copy)]
struct PyApparentPower {
    inner: powerio_prob::ApparentPower,
}

#[pymethods]
impl PyApparentPower {
    #[staticmethod]
    fn volt_amperes(value: f64) -> Self {
        Self {
            inner: powerio_prob::ApparentPower::from_volt_amperes(value),
        }
    }

    #[staticmethod]
    fn megavolt_amperes(value: f64) -> Self {
        Self {
            inner: powerio_prob::ApparentPower::from_megavolt_amperes(value),
        }
    }

    #[getter]
    fn value(&self) -> f64 {
        self.inner.value()
    }

    #[getter]
    fn unit(&self) -> &'static str {
        match self.inner.unit() {
            powerio_prob::ApparentPowerUnit::VoltAmperes => "volt_amperes",
            powerio_prob::ApparentPowerUnit::MegavoltAmperes => "megavolt_amperes",
            _ => "unknown",
        }
    }

    fn __repr__(&self) -> String {
        format!("ApparentPower.{}({:?})", self.unit(), self.value())
    }
}

fn operating_update_field(update: &powerio_prob::OperatingPointUpdate) -> &'static str {
    use powerio_prob::OperatingPointUpdate as U;
    match update {
        U::LoadActivePower { .. } => "load_active_power",
        U::LoadReactivePower { .. } => "load_reactive_power",
        U::GeneratorActivePower { .. } => "generator_active_power",
        U::GeneratorReactivePower { .. } => "generator_reactive_power",
        U::GeneratorVoltageMagnitude { .. } => "generator_voltage_magnitude",
        U::GeneratorInService { .. } => "generator_in_service",
        U::BranchInService { .. } => "branch_in_service",
        U::TransformerTapRatio { .. } => "transformer_tap_ratio",
        U::TransformerPhaseShift { .. } => "transformer_phase_shift",
        U::SwitchClosed { .. } => "switch_closed",
        _ => "unknown",
    }
}

#[pyclass(name = "OperatingPointUpdate", module = "powerio._powerio", frozen)]
#[derive(Clone)]
struct PyOperatingPointUpdate {
    inner: powerio_prob::OperatingPointUpdate,
}

#[pymethods]
impl PyOperatingPointUpdate {
    #[staticmethod]
    #[pyo3(signature = (load, p, *, terminal=None))]
    fn set_load_active_power(
        load: &PyComponentId,
        p: &PyActivePower,
        terminal: Option<String>,
    ) -> Self {
        Self {
            inner: powerio_prob::OperatingPointUpdate::LoadActivePower {
                load: load.inner.clone(),
                terminal,
                p: p.inner,
            },
        }
    }

    #[staticmethod]
    #[pyo3(signature = (load, q, *, terminal=None))]
    fn set_load_reactive_power(
        load: &PyComponentId,
        q: &PyReactivePower,
        terminal: Option<String>,
    ) -> Self {
        Self {
            inner: powerio_prob::OperatingPointUpdate::LoadReactivePower {
                load: load.inner.clone(),
                terminal,
                q: q.inner,
            },
        }
    }

    #[staticmethod]
    #[pyo3(signature = (generator, p, *, terminal=None))]
    fn set_generator_active_power(
        generator: &PyComponentId,
        p: &PyActivePower,
        terminal: Option<String>,
    ) -> Self {
        Self {
            inner: powerio_prob::OperatingPointUpdate::GeneratorActivePower {
                generator: generator.inner.clone(),
                terminal,
                p: p.inner,
            },
        }
    }

    #[staticmethod]
    #[pyo3(signature = (generator, q, *, terminal=None))]
    fn set_generator_reactive_power(
        generator: &PyComponentId,
        q: &PyReactivePower,
        terminal: Option<String>,
    ) -> Self {
        Self {
            inner: powerio_prob::OperatingPointUpdate::GeneratorReactivePower {
                generator: generator.inner.clone(),
                terminal,
                q: q.inner,
            },
        }
    }

    #[staticmethod]
    fn set_generator_voltage_magnitude(generator: &PyComponentId, vm_pu: f64) -> Self {
        Self {
            inner: powerio_prob::OperatingPointUpdate::GeneratorVoltageMagnitude {
                generator: generator.inner.clone(),
                vm_pu,
            },
        }
    }

    #[staticmethod]
    fn set_generator_in_service(generator: &PyComponentId, in_service: bool) -> Self {
        Self {
            inner: powerio_prob::OperatingPointUpdate::GeneratorInService {
                generator: generator.inner.clone(),
                in_service,
            },
        }
    }

    #[staticmethod]
    fn set_branch_in_service(branch: &PyComponentId, in_service: bool) -> Self {
        Self {
            inner: powerio_prob::OperatingPointUpdate::BranchInService {
                branch: branch.inner.clone(),
                in_service,
            },
        }
    }

    #[staticmethod]
    fn set_transformer_tap_ratio(transformer: &PyComponentId, tap_ratio: f64) -> Self {
        Self {
            inner: powerio_prob::OperatingPointUpdate::TransformerTapRatio {
                transformer: transformer.inner.clone(),
                tap_ratio,
            },
        }
    }

    #[staticmethod]
    fn set_transformer_phase_shift(transformer: &PyComponentId, shift_degrees: f64) -> Self {
        Self {
            inner: powerio_prob::OperatingPointUpdate::TransformerPhaseShift {
                transformer: transformer.inner.clone(),
                shift_degrees,
            },
        }
    }

    #[staticmethod]
    fn set_switch_closed(switch: &PyComponentId, closed: bool) -> Self {
        Self {
            inner: powerio_prob::OperatingPointUpdate::SwitchClosed {
                switch: switch.inner.clone(),
                closed,
            },
        }
    }

    #[getter]
    fn field(&self) -> &'static str {
        operating_update_field(&self.inner)
    }

    fn __repr__(&self) -> String {
        format!("OperatingPointUpdate(field={:?})", self.field())
    }
}

#[pyclass(name = "NetworkUpdate", module = "powerio._powerio", frozen)]
#[derive(Clone)]
struct PyNetworkUpdate {
    inner: powerio_prob::NetworkUpdate,
}

#[pymethods]
impl PyNetworkUpdate {
    #[staticmethod]
    #[pyo3(signature = (branch, rating, *, terminal=None))]
    fn set_branch_thermal_rating(
        branch: &PyComponentId,
        rating: &PyApparentPower,
        terminal: Option<String>,
    ) -> Self {
        Self {
            inner: powerio_prob::NetworkUpdate::BranchThermalRating {
                branch: branch.inner.clone(),
                terminal,
                rating: rating.inner,
            },
        }
    }

    #[getter]
    fn field(&self) -> &'static str {
        match self.inner {
            powerio_prob::NetworkUpdate::BranchThermalRating { .. } => "branch_thermal_rating",
            _ => "unknown",
        }
    }

    fn __repr__(&self) -> String {
        format!("NetworkUpdate(field={:?})", self.field())
    }
}

#[pyclass(name = "CalculationUpdate", module = "powerio._powerio", frozen)]
#[derive(Clone)]
struct PyCalculationUpdate {
    inner: powerio_prob::CalculationUpdate,
}

#[pymethods]
impl PyCalculationUpdate {
    #[new]
    fn new(update: &Bound<'_, PyAny>) -> PyResult<Self> {
        if let Ok(update) = update.extract::<PyRef<'_, PyOperatingPointUpdate>>() {
            Ok(Self {
                inner: powerio_prob::CalculationUpdate::OperatingPoint(update.inner.clone()),
            })
        } else if let Ok(update) = update.extract::<PyRef<'_, PyNetworkUpdate>>() {
            Ok(Self {
                inner: powerio_prob::CalculationUpdate::Network(update.inner.clone()),
            })
        } else {
            Err(PyTypeError::new_err(
                "CalculationUpdate takes an OperatingPointUpdate or NetworkUpdate",
            ))
        }
    }

    #[getter]
    fn data_role(&self) -> &'static str {
        match self.inner {
            powerio_prob::CalculationUpdate::OperatingPoint(_) => "operating_point",
            powerio_prob::CalculationUpdate::Network(_) => "network",
            _ => "unknown",
        }
    }

    fn __repr__(&self) -> String {
        format!("CalculationUpdate(data_role={:?})", self.data_role())
    }
}

fn updated_field_name(field: powerio_prob::UpdatedField) -> &'static str {
    use powerio_prob::UpdatedField as F;
    match field {
        F::LoadActivePower => "load_active_power",
        F::LoadReactivePower => "load_reactive_power",
        F::GeneratorActivePower => "generator_active_power",
        F::GeneratorReactivePower => "generator_reactive_power",
        F::GeneratorVoltageMagnitude => "generator_voltage_magnitude",
        F::GeneratorInService => "generator_in_service",
        F::BranchThermalRating => "branch_thermal_rating",
        F::BranchInService => "branch_in_service",
        F::TransformerTapRatio => "transformer_tap_ratio",
        F::TransformerPhaseShift => "transformer_phase_shift",
        F::SwitchClosed => "switch_closed",
        _ => "unknown",
    }
}

#[pyclass(name = "UpdateChange", module = "powerio._powerio", frozen)]
#[derive(Clone)]
struct PyUpdateChange {
    component_id: powerio_core::ComponentId,
    field: powerio_prob::UpdatedField,
    terminal: Option<String>,
}

impl From<&powerio_prob::UpdateChange> for PyUpdateChange {
    fn from(change: &powerio_prob::UpdateChange) -> Self {
        Self {
            component_id: change.component_id().clone(),
            field: change.field(),
            terminal: change.terminal().map(str::to_owned),
        }
    }
}

#[pymethods]
impl PyUpdateChange {
    #[getter]
    fn component_id(&self) -> PyComponentId {
        PyComponentId {
            inner: self.component_id.clone(),
        }
    }

    #[getter]
    fn field(&self) -> &'static str {
        updated_field_name(self.field)
    }

    #[getter]
    fn terminal(&self) -> Option<&str> {
        self.terminal.as_deref()
    }

    fn __repr__(&self) -> String {
        format!(
            "UpdateChange(component_id={:?}, field={:?}, terminal={:?})",
            self.component_id.to_string(),
            self.field(),
            self.terminal
        )
    }
}

#[pyclass(name = "UpdateReport", module = "powerio._powerio", frozen)]
struct PyUpdateReport {
    inner: powerio_prob::UpdateReport,
}

#[pymethods]
impl PyUpdateReport {
    #[getter]
    fn changes(&self) -> Vec<PyUpdateChange> {
        self.inner
            .changes()
            .iter()
            .map(PyUpdateChange::from)
            .collect()
    }

    #[getter]
    fn connectivity_changed(&self) -> bool {
        self.inner.connectivity_changed()
    }

    fn __len__(&self) -> usize {
        self.inner.changes().len()
    }

    fn __bool__(&self) -> bool {
        !self.inner.is_empty()
    }

    fn __repr__(&self) -> String {
        format!(
            "UpdateReport(changes={}, connectivity_changed={})",
            self.inner.changes().len(),
            self.inner.connectivity_changed()
        )
    }
}

type SiennaBundle<'py> = (Bound<'py, PyBytes>, Option<String>, Vec<PyDiagnostic>);

#[pyclass(name = "_PioModule", module = "powerio._powerio")]
struct PyPioModule {
    module: Option<powerio_core::PioModule<powerio::PioValue>>,
}

/// Rebuild a typed module around one value with every common record and the
/// retained source from another module. Sources are added first because
/// source map and diagnostic spans validate against them.
fn module_with_records<S, T>(
    module: &powerio_core::PioModule<S>,
    value: T,
) -> PyResult<powerio_core::PioModule<T>> {
    let mut out = powerio_core::PioModule::new(value).with_producer(module.producer().clone());
    for descriptor in module.sources() {
        out.add_source_descriptor(descriptor.clone())
            .map_err(|error| core_error_pyerr(&error))?;
    }
    for entry in module.source_map() {
        out.add_source_map_entry(entry.clone())
            .map_err(|error| core_error_pyerr(&error))?;
    }
    for diagnostic in module.diagnostics() {
        out.add_diagnostic(diagnostic.clone())
            .map_err(|error| core_error_pyerr(&error))?;
    }
    for entry in module.history() {
        out.add_history_entry(entry.clone())
            .map_err(|error| core_error_pyerr(&error))?;
    }
    for (namespace, value) in module.extensions() {
        out.insert_extension(namespace.clone(), value.clone())
            .map_err(|error| core_error_pyerr(&error))?;
    }
    Ok(match module.source() {
        Some(source) => out.with_source(source.clone()),
        None => out,
    })
}

impl PyPioModule {
    fn module(&self) -> PyResult<&powerio_core::PioModule<powerio::PioValue>> {
        self.module
            .as_ref()
            .ok_or_else(|| PyValueError::new_err("the module handle was consumed"))
    }

    fn child(&self, value: powerio::PioValue) -> PyResult<Self> {
        module_with_records(self.module()?, value).map(|module| Self {
            module: Some(module),
        })
    }

    fn ac_scuc_instance(&self) -> PyResult<&powerio::AcScucInstance> {
        match &self.module()?.value() {
            powerio::PioValue::AcScucInstance(instance) => Ok(instance),
            other => Err(PyTypeError::new_err(format!(
                "{} is not an AC security constrained unit commitment instance",
                other.type_name()
            ))),
        }
    }

    fn ac_scuc_solution(&self) -> PyResult<&powerio::AcScucSolution> {
        match &self.module()?.value() {
            powerio::PioValue::AcScucSolution(solution) => Ok(solution),
            other => Err(PyTypeError::new_err(format!(
                "{} is not an AC security constrained unit commitment solution",
                other.type_name()
            ))),
        }
    }

    fn ac_ots_instance(&self) -> PyResult<&powerio_prob::AcOtsInstance> {
        match &self.module()?.value() {
            powerio::PioValue::AcOtsInstance(instance) => Ok(instance),
            other => Err(PyTypeError::new_err(format!(
                "{} is not an AC optimal transmission switching instance",
                other.type_name()
            ))),
        }
    }

    fn ac_ots_solution(&self) -> PyResult<&powerio_prob::AcOtsSolution> {
        match &self.module()?.value() {
            powerio::PioValue::AcOtsSolution(solution) => Ok(solution),
            other => Err(PyTypeError::new_err(format!(
                "{} is not an AC optimal transmission switching solution",
                other.type_name()
            ))),
        }
    }

    fn balanced_calculation_network(&self) -> PyResult<&powerio::BalancedNetwork> {
        let value = &self.module()?.value();
        match value {
            powerio::PioValue::DcPfInstance(instance) => Ok(instance.network()),
            powerio::PioValue::AcPfInstance(instance) => Ok(instance.network()),
            powerio::PioValue::DcOpfInstance(instance) => Ok(instance.network()),
            powerio::PioValue::AcOpfInstance(instance) => Ok(instance.network()),
            powerio::PioValue::AcOtsInstance(instance) => Ok(instance.network()),
            powerio::PioValue::AcScucInstance(instance) => Ok(instance.network()),
            powerio::PioValue::DcPfSolution(solution) => Ok(solution.network()),
            powerio::PioValue::AcPfSolution(solution) => Ok(solution.network()),
            powerio::PioValue::DcOpfSolution(solution) => Ok(solution.network()),
            powerio::PioValue::AcOpfSolution(solution) => Ok(solution.network()),
            powerio::PioValue::AcOtsSolution(solution) => Ok(solution.network()),
            powerio::PioValue::SocwrOpfSolution(solution) => Ok(solution.network()),
            powerio::PioValue::AcScucSolution(solution) => Ok(solution.instance().network()),
            other => Err(PyTypeError::new_err(format!(
                "{} does not contain a balanced calculation",
                other.type_name()
            ))),
        }
    }

    fn multiconductor_calculation_network(&self) -> PyResult<&powerio::MulticonductorNetwork> {
        let value = &self.module()?.value();
        match value {
            powerio::PioValue::McAcPfInstance(instance) => Ok(instance.network()),
            powerio::PioValue::McAcOpfInstance(instance) => Ok(instance.network()),
            powerio::PioValue::McSequentialSimulation(sim) => Ok(sim.network()),
            powerio::PioValue::LinDist3FlowPfInstance(instance) => Ok(instance.network()),
            powerio::PioValue::LinDist3FlowOpfInstance(instance) => Ok(instance.network()),
            powerio::PioValue::McAcPfSolution(solution) => Ok(solution.network()),
            powerio::PioValue::McAcOpfSolution(solution) => Ok(solution.network()),
            powerio::PioValue::LinDist3FlowPfSolution(solution) => Ok(solution.network()),
            powerio::PioValue::LinDist3FlowOpfSolution(solution) => Ok(solution.network()),
            other => Err(PyTypeError::new_err(format!(
                "{} does not contain a multiconductor calculation",
                other.type_name()
            ))),
        }
    }

    fn mc_sequential_simulation(&self) -> PyResult<&powerio::McSequentialSimulation> {
        match &self.module()?.value() {
            powerio::PioValue::McSequentialSimulation(sim) => Ok(sim),
            other => Err(PyTypeError::new_err(format!(
                "{} is not powerio.McSequentialSimulation",
                other.type_name()
            ))),
        }
    }
}

fn collection_values(values: &Bound<'_, PyList>) -> PyResult<Vec<powerio::PioValue>> {
    values
        .iter()
        .map(|value| {
            let module = value.extract::<PyRef<'_, PyPioModule>>()?;
            Ok(module.module()?.value().clone())
        })
        .collect()
}

enum PyUpdateBatch {
    Empty,
    OperatingPoint(Vec<powerio_prob::OperatingPointUpdate>),
    Network(Vec<powerio_prob::NetworkUpdate>),
    Calculation(Vec<powerio_prob::CalculationUpdate>),
}

fn extract_update_batch(updates: &Bound<'_, PyAny>) -> PyResult<PyUpdateBatch> {
    let mut operating = Vec::new();
    let mut network = Vec::new();
    let mut calculation = Vec::new();
    let iterator = updates
        .try_iter()
        .map_err(|_| PyTypeError::new_err("updates must be an iterable of typed updates"))?;
    for item in iterator {
        let item = item?;
        if let Ok(update) = item.extract::<PyRef<'_, PyOperatingPointUpdate>>() {
            if !network.is_empty() || !calculation.is_empty() {
                return Err(PyTypeError::new_err(
                    "one update batch cannot mix update classes",
                ));
            }
            operating.push(update.inner.clone());
        } else if let Ok(update) = item.extract::<PyRef<'_, PyNetworkUpdate>>() {
            if !operating.is_empty() || !calculation.is_empty() {
                return Err(PyTypeError::new_err(
                    "one update batch cannot mix update classes",
                ));
            }
            network.push(update.inner.clone());
        } else if let Ok(update) = item.extract::<PyRef<'_, PyCalculationUpdate>>() {
            if !operating.is_empty() || !network.is_empty() {
                return Err(PyTypeError::new_err(
                    "one update batch cannot mix update classes",
                ));
            }
            calculation.push(update.inner.clone());
        } else {
            return Err(PyTypeError::new_err(
                "typed updates must be OperatingPointUpdate, NetworkUpdate, or CalculationUpdate values",
            ));
        }
    }
    if !operating.is_empty() {
        Ok(PyUpdateBatch::OperatingPoint(operating))
    } else if !network.is_empty() {
        Ok(PyUpdateBatch::Network(network))
    } else if !calculation.is_empty() {
        Ok(PyUpdateBatch::Calculation(calculation))
    } else {
        Ok(PyUpdateBatch::Empty)
    }
}

macro_rules! apply_typed_updates {
    ($source:expr, $value:expr, $updates:expr, $wrap:path $(,)?) => {{
        let mut typed = module_with_records($source, $value.clone())?;
        let report = powerio_prob::apply_updates(&mut typed, $updates)
            .map_err(|error| core_error_pyerr(&error))?;
        let updated_value = $wrap(typed.value().clone());
        let updated = module_with_records(&typed, updated_value)?;
        Ok((updated, report))
    }};
}

fn apply_operating_point_updates(
    source: &powerio_core::PioModule<powerio::PioValue>,
    updates: &[powerio_prob::OperatingPointUpdate],
) -> PyResult<(
    powerio_core::PioModule<powerio::PioValue>,
    powerio_prob::UpdateReport,
)> {
    match &source.value() {
        powerio::PioValue::BalancedNetwork(value) => {
            apply_typed_updates!(source, value, updates, powerio::PioValue::BalancedNetwork)
        }
        powerio::PioValue::MulticonductorNetwork(value) => apply_typed_updates!(
            source,
            value,
            updates,
            powerio::PioValue::MulticonductorNetwork,
        ),
        powerio::PioValue::BalancedOperatingPoint(value) => apply_typed_updates!(
            source,
            value,
            updates,
            powerio::PioValue::BalancedOperatingPoint,
        ),
        powerio::PioValue::MulticonductorOperatingPoint(value) => apply_typed_updates!(
            source,
            value,
            updates,
            powerio::PioValue::MulticonductorOperatingPoint,
        ),
        value => Err(PyTypeError::new_err(format!(
            "OperatingPointUpdate cannot be applied to {}",
            value.type_name()
        ))),
    }
}

fn apply_network_updates(
    source: &powerio_core::PioModule<powerio::PioValue>,
    updates: &[powerio_prob::NetworkUpdate],
) -> PyResult<(
    powerio_core::PioModule<powerio::PioValue>,
    powerio_prob::UpdateReport,
)> {
    match &source.value() {
        powerio::PioValue::BalancedNetwork(value) => {
            apply_typed_updates!(source, value, updates, powerio::PioValue::BalancedNetwork)
        }
        powerio::PioValue::MulticonductorNetwork(value) => apply_typed_updates!(
            source,
            value,
            updates,
            powerio::PioValue::MulticonductorNetwork,
        ),
        value => Err(PyTypeError::new_err(format!(
            "NetworkUpdate cannot be applied to {}",
            value.type_name()
        ))),
    }
}

fn apply_calculation_updates(
    source: &powerio_core::PioModule<powerio::PioValue>,
    updates: &[powerio_prob::CalculationUpdate],
) -> PyResult<(
    powerio_core::PioModule<powerio::PioValue>,
    powerio_prob::UpdateReport,
)> {
    match &source.value() {
        powerio::PioValue::DcPfInstance(value) => {
            apply_typed_updates!(source, value, updates, powerio::PioValue::DcPfInstance)
        }
        powerio::PioValue::AcPfInstance(value) => {
            apply_typed_updates!(source, value, updates, powerio::PioValue::AcPfInstance)
        }
        powerio::PioValue::DcOpfInstance(value) => {
            apply_typed_updates!(source, value, updates, powerio::PioValue::DcOpfInstance)
        }
        powerio::PioValue::AcOpfInstance(value) => {
            apply_typed_updates!(source, value, updates, powerio::PioValue::AcOpfInstance)
        }
        powerio::PioValue::McAcPfInstance(value) => {
            apply_typed_updates!(source, value, updates, powerio::PioValue::McAcPfInstance)
        }
        powerio::PioValue::McAcOpfInstance(value) => {
            apply_typed_updates!(source, value, updates, powerio::PioValue::McAcOpfInstance)
        }
        value => Err(PyTypeError::new_err(format!(
            "CalculationUpdate cannot be applied to {}",
            value.type_name()
        ))),
    }
}

fn apply_bus_load_active_power_to_module(
    source: &powerio_core::PioModule<powerio::PioValue>,
    bus_id: usize,
    total: powerio_prob::ActivePower,
    allocation: &str,
) -> PyResult<(
    powerio_core::PioModule<powerio::PioValue>,
    powerio_prob::UpdateReport,
)> {
    let allocation = match allocation {
        "equal" => powerio_prob::LoadAllocation::Equal,
        "proportional_to_current_active_power" => {
            powerio_prob::LoadAllocation::ProportionalToCurrentActivePower
        }
        _ => {
            return Err(PyValueError::new_err(
                "allocation must be 'equal' or 'proportional_to_current_active_power'",
            ));
        }
    };

    macro_rules! apply_to {
        ($value:expr, $wrap:path) => {{
            let mut typed = module_with_records(source, $value.clone())?;
            let report = powerio_prob::apply_bus_load_active_power(
                &mut typed,
                powerio_tx::BusId(bus_id),
                total,
                allocation,
            )
            .map_err(|error| core_error_pyerr(&error))?;
            let updated = module_with_records(&typed, $wrap(typed.value().clone()))?;
            Ok((updated, report))
        }};
    }

    match &source.value() {
        powerio::PioValue::DcPfInstance(value) => {
            apply_to!(value, powerio::PioValue::DcPfInstance)
        }
        powerio::PioValue::AcPfInstance(value) => {
            apply_to!(value, powerio::PioValue::AcPfInstance)
        }
        powerio::PioValue::DcOpfInstance(value) => {
            apply_to!(value, powerio::PioValue::DcOpfInstance)
        }
        powerio::PioValue::AcOpfInstance(value) => {
            apply_to!(value, powerio::PioValue::AcOpfInstance)
        }
        value => Err(PyTypeError::new_err(format!(
            "a bus load allocation requires a balanced power flow or optimal power flow instance; received {}",
            value.type_name()
        ))),
    }
}

fn apply_update_batch(
    source: &powerio_core::PioModule<powerio::PioValue>,
    batch: &PyUpdateBatch,
) -> PyResult<(
    powerio_core::PioModule<powerio::PioValue>,
    powerio_prob::UpdateReport,
)> {
    match batch {
        PyUpdateBatch::Empty => Ok((
            module_with_records(source, source.value().clone())?,
            powerio_prob::UpdateReport::default(),
        )),
        PyUpdateBatch::OperatingPoint(updates) => apply_operating_point_updates(source, updates),
        PyUpdateBatch::Network(updates) => apply_network_updates(source, updates),
        PyUpdateBatch::Calculation(updates) => apply_calculation_updates(source, updates),
    }
}

fn collection_update_target_mut<'a>(
    value: &'a mut powerio::PioValue,
    time_index: Option<usize>,
    scenario_id: Option<&str>,
) -> PyResult<&'a mut powerio::PioValue> {
    match value {
        powerio::PioValue::TimeSeries(series) => {
            let Some(index) = time_index else {
                return Err(PyTypeError::new_err(
                    "a TimeSeries entry update requires a time index",
                ));
            };
            let target = series
                .get_mut(index)
                .ok_or_else(|| PyValueError::new_err("time series index out of range"))?;
            collection_update_target_mut(target, None, scenario_id)
        }
        powerio::PioValue::ScenarioSet(scenarios) => {
            let Some(id) = scenario_id else {
                return Err(PyTypeError::new_err(
                    "a ScenarioSet entry update requires a scenario ID",
                ));
            };
            let target = scenarios
                .get_mut(id)
                .ok_or_else(|| PyValueError::new_err(format!("unknown scenario ID {id:?}")))?;
            collection_update_target_mut(target, time_index, None)
        }
        _ if time_index.is_none() && scenario_id.is_none() => Ok(value),
        _ if time_index.is_some() => Err(PyTypeError::new_err(
            "the selected value is not a TimeSeries",
        )),
        _ => Err(PyTypeError::new_err(
            "the selected value is not a ScenarioSet",
        )),
    }
}

fn apply_collection_entry_updates(
    source: &powerio_core::PioModule<powerio::PioValue>,
    time_index: Option<usize>,
    scenario_id: Option<&str>,
    batch: &PyUpdateBatch,
) -> PyResult<(
    powerio_core::PioModule<powerio::PioValue>,
    powerio_prob::UpdateReport,
)> {
    let mut parent_value = source.value().clone();
    let entry_value =
        collection_update_target_mut(&mut parent_value, time_index, scenario_id)?.clone();
    let entry_module = module_with_records(source, entry_value)?;
    let (updated_entry, report) = apply_update_batch(&entry_module, batch)?;
    *collection_update_target_mut(&mut parent_value, time_index, scenario_id)? =
        updated_entry.value().clone();
    let updated_parent = module_with_records(&updated_entry, parent_value)?;
    Ok((updated_parent, report))
}

#[pymethods]
impl PyPioModule {
    /// Clone this owner rooted module without serializing its value.
    fn _copy(&self) -> PyResult<Self> {
        Ok(Self {
            module: Some(self.module()?.clone()),
        })
    }

    /// Return a copy that emits from its value instead of replaying source bytes.
    fn sever_source(&self) -> PyResult<Self> {
        Ok(Self {
            module: Some(self.module()?.clone().sever_source()),
        })
    }

    /// The namespaces of the extensions this module carries, in key order.
    #[getter]
    fn _extension_keys(&self) -> PyResult<Vec<String>> {
        Ok(self.module()?.extensions().keys().cloned().collect())
    }

    /// One extension as JSON text, or `None` when the module has none under
    /// `namespace`. Reading a key never serializes the value or the rest of
    /// the module.
    fn _extension_json(&self, namespace: &str) -> PyResult<Option<String>> {
        self.module()?
            .extensions()
            .get(namespace)
            .map(|value| serde_json::to_string(value).map_err(serialize_pyerr))
            .transpose()
    }

    /// A copy of this module with `text`, a JSON document, stored under
    /// `namespace`, replacing an extension already there. The copy keeps the
    /// value, diagnostics, sources, and history; the original is unchanged.
    fn _with_extension_json(&self, namespace: &str, text: &str) -> PyResult<Self> {
        let value: serde_json::Value = serde_json::from_str(text).map_err(serialize_pyerr)?;
        let mut module = self.module()?.clone();
        // A replaced Sienna document can supply retained fields, but must
        // never be mistaken for the original parse during bundle replay.
        if namespace == "org.eigenergy.powerio.sienna"
            && module
                .extensions()
                .get(namespace)
                .is_some_and(|old| old != &value)
            && module
                .source()
                .and_then(powerio_core::Source::format)
                .and_then(|id| powerio_tx::parse_target_format(id.as_str()))
                .is_some_and(|format| matches!(format, powerio_tx::TargetFormat::SiennaJson { .. }))
        {
            module = module.sever_source();
        }
        module
            .insert_extension(namespace, value)
            .map_err(|error| core_error_pyerr(&error))?;
        Ok(Self {
            module: Some(module),
        })
    }

    /// Construct one typed time series from owner rooted PowerIO values.
    #[staticmethod]
    fn _from_time_series(
        values: &Bound<'_, PyList>,
        time_points: Vec<(String, Option<f64>)>,
    ) -> PyResult<Self> {
        let values = collection_values(values)?;
        let time_points = time_points
            .into_iter()
            .map(|(label, duration_seconds)| {
                let duration = duration_seconds
                    .map(|seconds| {
                        Duration::try_from_secs_f64(seconds).map_err(|_| {
                            PyValueError::new_err(format!(
                                "time point {label:?} duration must be finite and nonnegative"
                            ))
                        })
                    })
                    .transpose()?;
                powerio_core::TimePoint::new(label, duration)
                    .map_err(|error| core_error_pyerr(&error))
            })
            .collect::<PyResult<Vec<_>>>()?;
        let series = powerio::PioTimeSeries::from_values(time_points, values)
            .map_err(|error| core_error_pyerr(&error))?;
        Ok(Self {
            module: Some(powerio_core::PioModule::new(powerio::PioValue::TimeSeries(
                series,
            ))),
        })
    }

    /// Construct one typed scenario set from owner rooted PowerIO values.
    #[staticmethod]
    #[pyo3(signature = (values, ids, probabilities=None))]
    fn _from_scenario_set(
        values: &Bound<'_, PyList>,
        ids: Vec<String>,
        probabilities: Option<HashMap<String, f64>>,
    ) -> PyResult<Self> {
        let values = collection_values(values)?;
        if values.len() != ids.len() {
            return Err(PyValueError::new_err(format!(
                "scenario set has {} values for {} IDs",
                values.len(),
                ids.len()
            )));
        }
        if let Some(probabilities) = &probabilities
            && (probabilities.len() != ids.len()
                || ids.iter().any(|id| !probabilities.contains_key(id)))
        {
            return Err(PyValueError::new_err(
                "scenario probabilities must name every scenario ID exactly once",
            ));
        }
        let scenarios = ids
            .into_iter()
            .zip(values)
            .map(|(id, value)| {
                let probability = probabilities
                    .as_ref()
                    .and_then(|probabilities| probabilities.get(&id))
                    .copied();
                let id =
                    powerio_core::ScenarioId::new(id).map_err(|error| core_error_pyerr(&error))?;
                Ok(powerio_core::Scenario::new(id, probability, value))
            })
            .collect::<PyResult<Vec<_>>>()?;
        let scenarios = powerio::PioScenarioSet::from_scenarios(scenarios)
            .map_err(|error| core_error_pyerr(&error))?;
        Ok(Self {
            module: Some(powerio_core::PioModule::new(
                powerio::PioValue::ScenarioSet(scenarios),
            )),
        })
    }

    /// Wrap an existing balanced network value in a module without serializing
    /// or reparsing it. Common records and retained source remain attached.
    #[staticmethod]
    fn from_balanced_network(network: &PyBalancedNetwork) -> PyResult<Self> {
        module_with_records(
            &network.module,
            powerio::PioValue::BalancedNetwork(network.inner().clone()),
        )
        .map(|module| Self {
            module: Some(module),
        })
    }

    /// Wrap an existing multiconductor network value in a module without
    /// serializing or reparsing it. Common records and retained source remain
    /// attached.
    #[staticmethod]
    fn from_multiconductor_network(network: &PyMulticonductorNetwork) -> PyResult<Self> {
        module_with_records(
            &network.module,
            powerio::PioValue::MulticonductorNetwork(network.inner().clone()),
        )
        .map(|module| Self {
            module: Some(module),
        })
    }

    /// Private path acquisition used by the public `parse` function.
    #[staticmethod]
    #[pyo3(signature = (path, format=None, sincal=None, acquisition_root=None, sincal_balanced=None, dss_limits=None))]
    fn _parse_path(
        path: &str,
        format: Option<&str>,
        sincal: Option<SincalSelection>,
        acquisition_root: Option<&str>,
        sincal_balanced: Option<SincalBalancedSelection>,
        dss_limits: Option<DssLimits>,
    ) -> PyResult<Self> {
        let source = powerio_core::Source::open(Path::new(path))
            .map_err(|error| core_open_pyerr(Path::new(path), &error))?;
        let mut options = parse_options(format, sincal, sincal_balanced)?;
        options.acquisition_root = acquisition_root.map(std::path::PathBuf::from);
        apply_dss_limits(&mut options, dss_limits);
        powerio::parse_with_options(source, &options)
            .map(|module| Self {
                module: Some(module),
            })
            .map_err(|error| core_error_pyerr(&error))
    }

    /// Private memory acquisition used for bytes-like and file-like sources.
    #[staticmethod]
    #[pyo3(signature = (data, name, format=None, sincal=None, named_buffers=None, sincal_balanced=None, dss_limits=None))]
    fn _parse_memory(
        data: &[u8],
        name: &str,
        format: Option<&str>,
        sincal: Option<SincalSelection>,
        named_buffers: Option<Vec<(String, Vec<u8>)>>,
        sincal_balanced: Option<SincalBalancedSelection>,
        dss_limits: Option<DssLimits>,
    ) -> PyResult<Self> {
        let mut source = powerio_core::Source::from_memory(name, data)
            .map_err(|error| core_error_pyerr(&error))?;
        for (name, bytes) in named_buffers.unwrap_or_default() {
            source = source
                .with_named_buffer(name, bytes)
                .map_err(|error| core_error_pyerr(&error))?;
        }
        let mut options = parse_options(format, sincal, sincal_balanced)?;
        apply_dss_limits(&mut options, dss_limits);
        powerio::parse_with_options(source, &options)
            .map(|module| Self {
                module: Some(module),
            })
            .map_err(|error| core_error_pyerr(&error))
    }

    #[staticmethod]
    #[pyo3(signature = (path, override_controls_off=false, load_law_policy="qualified_dss_subset", acquisition_root=None, dss_limits=None))]
    fn _import_dss_simulation_path(
        path: &str,
        override_controls_off: bool,
        load_law_policy: &str,
        acquisition_root: Option<&str>,
        dss_limits: Option<DssLimits>,
    ) -> PyResult<Self> {
        let mut source = powerio_core::Source::open(Path::new(path))
            .map_err(|error| core_open_pyerr(Path::new(path), &error))?;
        if let Some(root) = acquisition_root {
            source = source
                .with_acquisition_root(std::path::PathBuf::from(root))
                .map_err(|error| core_error_pyerr(&error))?;
        }
        let options =
            dss_simulation_import_options(override_controls_off, load_law_policy, dss_limits)?;
        powerio::import_dss_sequential_simulation_with_options(source, &options)
            .map(|module| Self {
                module: Some(module.map_value(powerio::PioValue::McSequentialSimulation)),
            })
            .map_err(|error| core_error_pyerr(&error))
    }

    #[staticmethod]
    #[pyo3(signature = (data, name, override_controls_off=false, load_law_policy="qualified_dss_subset", named_buffers=None, dss_limits=None))]
    fn _import_dss_simulation_memory(
        data: &[u8],
        name: &str,
        override_controls_off: bool,
        load_law_policy: &str,
        named_buffers: Option<Vec<(String, Vec<u8>)>>,
        dss_limits: Option<DssLimits>,
    ) -> PyResult<Self> {
        let mut source = powerio_core::Source::from_memory(name, data)
            .map_err(|error| core_error_pyerr(&error))?;
        for (buf_name, bytes) in named_buffers.unwrap_or_default() {
            source = source
                .with_named_buffer(buf_name, bytes)
                .map_err(|error| core_error_pyerr(&error))?;
        }
        let options =
            dss_simulation_import_options(override_controls_off, load_law_policy, dss_limits)?;
        powerio::import_dss_sequential_simulation_with_options(source, &options)
            .map(|module| Self {
                module: Some(module.map_value(powerio::PioValue::McSequentialSimulation)),
            })
            .map_err(|error| core_error_pyerr(&error))
    }

    #[staticmethod]
    fn _deserialize_path(path: &str) -> PyResult<Self> {
        let source = powerio_core::Source::open(Path::new(path))
            .map_err(|error| core_open_pyerr(Path::new(path), &error))?;
        powerio::deserialize(source)
            .map(|module| Self {
                module: Some(module),
            })
            .map_err(|error| core_error_pyerr(&error))
    }

    #[staticmethod]
    fn _deserialize_memory(data: &[u8]) -> PyResult<Self> {
        let source = powerio_core::Source::from_memory("<memory>.pio.json", data)
            .map_err(|error| core_error_pyerr(&error))?;
        powerio::deserialize(source)
            .map(|module| Self {
                module: Some(module),
            })
            .map_err(|error| core_error_pyerr(&error))
    }

    fn _sienna_companion(&self) -> PyResult<Option<&str>> {
        let doc = self
            .module()?
            .extensions()
            .get("org.eigenergy.powerio.sienna")
            .ok_or_else(|| PyValueError::new_err("Expected a retained Sienna document"))?;
        powerio_tx::format::__sienna_companion(doc).map_err(core_pyerr)
    }

    // Called only while constructing the bundle, before publishing its handle.
    fn _attach_sienna_arrays(&mut self, text: &str) -> PyResult<()> {
        let value = serde_json::from_str(text).map_err(serialize_pyerr)?;
        self.module
            .as_mut()
            .ok_or_else(|| PyValueError::new_err("the module handle was consumed"))?
            .insert_extension("org.eigenergy.powerio.sienna.arrays", value)
            .map_err(|error| core_error_pyerr(&error))?;
        Ok(())
    }

    fn _emit_sienna_bundle<'py>(
        &self,
        py: Python<'py>,
        format: &str,
    ) -> PyResult<Option<SiennaBundle<'py>>> {
        let module = self.module()?;
        let Some(source) = module.extensions().get("org.eigenergy.powerio.sienna") else {
            return Ok(None);
        };
        let (network, findings) = powerio::__balanced_projection(module.value(), format)
            .ok_or_else(|| PyValueError::new_err("Expected a Sienna electrical network"))?;
        let replay = if matches!(module.value(), powerio::PioValue::BalancedNetwork(_)) {
            module.source()
        } else {
            None
        };
        let target = powerio_tx::parse_target_format(format)
            .ok_or_else(|| PyValueError::new_err("Expected a Sienna version"))?;
        let filename = powerio_tx::format::__sienna_companion(source).map_err(core_pyerr)?;
        let (bytes, mut diagnostics) =
            powerio_tx::format::__emit_sienna_bundle(&network, source, replay, target)
                .map_err(core_pyerr)?;
        diagnostics.extend(findings);
        Ok(Some((
            PyBytes::new(py, &bytes),
            filename.map(str::to_owned),
            diagnostics.iter().map(PyDiagnostic::from).collect(),
        )))
    }

    fn _pypsa_series<'py>(
        &self,
        py: Python<'py>,
        max_bytes: usize,
    ) -> PyResult<(Bound<'py, PyDict>, Bound<'py, PyDict>)> {
        let (csv, columns) =
            powerio::__pypsa_series(self.module()?, max_bytes).map_err(|e| core_error_pyerr(&e))?;
        let frames = PyDict::new(py);
        for (key, values) in columns {
            // Native endian, snapshot-major, no Python float per cell.
            let data = PyBytes::new_with(py, values.len() * size_of::<f64>(), |bytes| {
                let (slots, _) = bytes.as_chunks_mut::<{ size_of::<f64>() }>();
                for (slot, value) in slots.iter_mut().zip(values) {
                    *slot = value.to_ne_bytes();
                }
                Ok(())
            })?;
            frames.set_item(key, data)?;
        }
        Ok((inventory_to_py(py, csv)?, frames))
    }

    fn _emit_memory<'py>(&self, py: Python<'py>, format: &str) -> PyResult<Bound<'py, PyDict>> {
        let destination =
            powerio_core::Destination::memory("case").map_err(|error| core_error_pyerr(&error))?;
        let result = powerio::emit(self.module()?, format, destination)
            .map_err(|error| core_error_pyerr(&error))?;
        emit_result_to_py(py, result)
    }

    fn _emit_path<'py>(
        &self,
        py: Python<'py>,
        format: &str,
        path: &str,
    ) -> PyResult<Bound<'py, PyDict>> {
        let result = powerio::emit(
            self.module()?,
            format,
            powerio_core::Destination::path(path),
        )
        .map_err(|error| core_error_pyerr(&error))?;
        emit_result_to_py(py, result)
    }

    fn _serialize_memory<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let destination = powerio_core::Destination::memory("module.pio.json")
            .map_err(|error| core_error_pyerr(&error))?;
        let result = powerio::serialize(self.module()?, destination)
            .map_err(|error| core_error_pyerr(&error))?;
        emit_result_to_py(py, result)
    }

    fn _serialize_path<'py>(&self, py: Python<'py>, path: &str) -> PyResult<Bound<'py, PyDict>> {
        let result = powerio::serialize(self.module()?, powerio_core::Destination::path(path))
            .map_err(|error| core_error_pyerr(&error))?;
        emit_result_to_py(py, result)
    }

    fn _to_dc_pf_instance(&self) -> PyResult<Self> {
        let module = powerio::transform::to_dc_pf_instance(self.module()?)
            .map_err(|error| core_error_pyerr(&error))?
            .map_value(powerio::PioValue::DcPfInstance);
        Ok(Self {
            module: Some(module),
        })
    }

    fn _to_ac_pf_instance(&self) -> PyResult<Self> {
        let module = powerio::transform::to_ac_pf_instance(self.module()?)
            .map_err(|error| core_error_pyerr(&error))?
            .map_value(powerio::PioValue::AcPfInstance);
        Ok(Self {
            module: Some(module),
        })
    }

    fn _to_dc_opf_instance(&self) -> PyResult<Self> {
        let module = powerio::transform::to_dc_opf_instance(self.module()?)
            .map_err(|error| core_error_pyerr(&error))?
            .map_value(powerio::PioValue::DcOpfInstance);
        Ok(Self {
            module: Some(module),
        })
    }

    fn _to_ac_opf_instance(&self) -> PyResult<Self> {
        let module = powerio::transform::to_ac_opf_instance(self.module()?)
            .map_err(|error| core_error_pyerr(&error))?
            .map_value(powerio::PioValue::AcOpfInstance);
        Ok(Self {
            module: Some(module),
        })
    }

    fn _to_ac_ots_instance(&self) -> PyResult<Self> {
        let module = powerio::transform::to_ac_ots_instance(self.module()?)
            .map_err(|error| core_error_pyerr(&error))?
            .map_value(powerio::PioValue::AcOtsInstance);
        Ok(Self {
            module: Some(module),
        })
    }

    /// Construct, or reconfigure, an AC optimal transmission switching
    /// instance with explicit options. The wrapper calls `_to_ac_ots_instance`
    /// when no option is given, as the C ABI does for NULL options.
    #[allow(clippy::too_many_arguments)]
    fn _to_ac_ots_instance_with_options(
        &self,
        switchable: &str,
        identities: Vec<String>,
        switching_costs: Vec<(String, f64, f64)>,
        islanding: &str,
        max_open: Option<usize>,
        max_switched: Option<usize>,
        current_limits: &str,
        stated_current_limits: Vec<(String, Option<f64>, Option<f64>)>,
    ) -> PyResult<Self> {
        let mut options = powerio_prob::AcOtsOptions::default();
        options.switchable = match switchable {
            "only" => powerio_prob::BranchSelection::Only(identities),
            "all" | "none" if !identities.is_empty() => {
                return Err(PyValueError::new_err(format!(
                    "identities name branches, but the selection is '{switchable}'; \
                     identities require 'only'"
                )));
            }
            "all" => powerio_prob::BranchSelection::All,
            "none" => powerio_prob::BranchSelection::None,
            other => {
                return Err(PyValueError::new_err(format!(
                    "unknown branch selection '{other}'; expected 'all', 'none', or a list of branch identities"
                )));
            }
        };
        options.switching_costs = switching_costs
            .into_iter()
            .map(|(id, open, close)| powerio_prob::BranchSwitchingCost::new(id, open, close))
            .collect();
        options.islanding = match islanding {
            "forbidden" => powerio_prob::IslandingPolicy::Forbidden,
            "allowed" => powerio_prob::IslandingPolicy::Allowed,
            other => {
                return Err(PyValueError::new_err(format!(
                    "unknown islanding policy '{other}'; expected 'forbidden' or 'allowed'"
                )));
            }
        };
        options.max_open = max_open;
        options.max_switched = max_switched;
        options.current_limits = match current_limits {
            "skip" => powerio_prob::CurrentLimitPolicy::Skip,
            "stated" => powerio_prob::CurrentLimitPolicy::Stated,
            "derive_from_rate_a" => powerio_prob::CurrentLimitPolicy::DeriveFromRateA,
            other => {
                return Err(PyValueError::new_err(format!(
                    "unknown current limit policy '{other}'; expected 'skip', 'stated', or 'derive_from_rate_a'"
                )));
            }
        };
        options.stated_current_limits = stated_current_limits
            .into_iter()
            .map(|(id, from_pu, to_pu)| powerio_prob::BranchCurrentLimit::new(id, from_pu, to_pu))
            .collect();
        let module = powerio::transform::to_ac_ots_instance_with_options(self.module()?, options)
            .map_err(|error| core_error_pyerr(&error))?
            .map_value(powerio::PioValue::AcOtsInstance);
        Ok(Self {
            module: Some(module),
        })
    }

    /// The switching options an AC OTS instance states, spelled as the
    /// keyword arguments of `PioModule.to_ac_ots_instance`.
    fn _ac_ots_options<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let options = self.ac_ots_instance()?.options();
        let out = PyDict::new(py);
        match &options.switchable {
            powerio_prob::BranchSelection::Only(identities) => {
                out.set_item("switchable", PyList::new(py, identities)?)?;
            }
            other => out.set_item("switchable", other.kind_name())?,
        }
        let costs = PyDict::new(py);
        for cost in &options.switching_costs {
            costs.set_item(&cost.id, (cost.open_cost, cost.close_cost))?;
        }
        out.set_item("switching_costs", costs)?;
        out.set_item("islanding", options.islanding.name())?;
        out.set_item("max_open", options.max_open)?;
        out.set_item("max_switched", options.max_switched)?;
        out.set_item("current_limits", options.current_limits.name())?;
        let limits = PyDict::new(py);
        for limit in &options.stated_current_limits {
            limits.set_item(&limit.id, (limit.from_pu, limit.to_pu))?;
        }
        out.set_item("stated_current_limits", limits)?;
        Ok(out)
    }

    /// Every physical branch of an AC OTS instance in table order, with its
    /// resolved switching settings.
    fn _ac_ots_branches<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let out = PyList::empty(py);
        for branch in self.ac_ots_instance()?.branches() {
            let row = PyDict::new(py);
            row.set_item("id", &branch.id)?;
            row.set_item("initial_closed", branch.initial_closed)?;
            row.set_item("switchable", branch.switchable)?;
            row.set_item(
                "switching_cost",
                branch.switching_cost.map(|cost| (cost.open, cost.close)),
            )?;
            row.set_item(
                "stated_current",
                (branch.stated_current.from_pu, branch.stated_current.to_pu),
            )?;
            row.set_item("current", (branch.current.from_pu, branch.current.to_pu))?;
            out.append(row)?;
        }
        Ok(out)
    }

    /// Check a final branch status vector and return its switching cost.
    fn _ac_ots_validate_topology(&self, branch_closed: Vec<bool>) -> PyResult<f64> {
        self.ac_ots_instance()?
            .validate_topology(&branch_closed)
            .map_err(|error| core_error_pyerr(&error))
    }

    /// The AC OPF module over a final topology, and the diagnostics that
    /// report the switching data it drops.
    fn _ac_ots_fix_topology(
        &self,
        branch_closed: Vec<bool>,
    ) -> PyResult<(Self, Vec<PyDiagnostic>)> {
        let module = self.module()?;
        let inherited = module.diagnostics().len();
        let derived = powerio::transform::fix_ac_ots_topology(
            module,
            self.ac_ots_instance()?,
            &branch_closed,
        )
        .map_err(|error| core_error_pyerr(&error))?
        .map_value(powerio::PioValue::AcOpfInstance);
        let diagnostics = derived.diagnostics()[inherited..]
            .iter()
            .map(PyDiagnostic::from)
            .collect();
        Ok((
            Self {
                module: Some(derived),
            },
            diagnostics,
        ))
    }

    /// Attach the AC OPF solution computed on this instance's fixed topology.
    fn _ac_ots_solution(
        &self,
        branch_closed: Vec<bool>,
        ac_solution: PyRef<'_, Self>,
    ) -> PyResult<Self> {
        let ac_solution = match ac_solution.module()?.value() {
            powerio::PioValue::AcOpfSolution(solution) => solution.clone(),
            other => {
                return Err(PyTypeError::new_err(format!(
                    "the AC solution must be powerio.AcOpfSolution; this value is {}",
                    other.type_name()
                )));
            }
        };
        let module = powerio::transform::ac_ots_solution(
            self.module()?,
            self.ac_ots_instance()?,
            branch_closed,
            ac_solution,
        )
        .map_err(|error| core_error_pyerr(&error))?
        .map_value(powerio::PioValue::AcOtsSolution);
        Ok(Self {
            module: Some(module),
        })
    }

    fn _ac_ots_branch_order(&self) -> PyResult<Vec<String>> {
        Ok(self
            .ac_ots_instance()?
            .branch_order()
            .map(str::to_owned)
            .collect())
    }

    fn _ac_ots_initial_closed(&self) -> PyResult<Vec<bool>> {
        Ok(self.ac_ots_instance()?.initial_closed())
    }

    fn _ac_ots_solution_ac_dispatch(&self) -> PyResult<Self> {
        self.child(powerio::PioValue::AcOpfSolution(
            self.ac_ots_solution()?.ac_solution().clone(),
        ))
    }

    /// The final branch statuses of an AC OTS solution, in branch table order.
    fn _ac_ots_solution_branch_closed(&self) -> PyResult<Vec<bool>> {
        Ok(self.ac_ots_solution()?.branch_closed().to_vec())
    }

    /// The switching cost, open count, switched count, and objective of an
    /// AC OTS solution.
    fn _ac_ots_solution_summary(&self) -> PyResult<(f64, usize, usize, f64)> {
        let solution = self.ac_ots_solution()?;
        Ok((
            solution.switching_cost(),
            solution.branches_open(),
            solution.branches_switched(),
            solution.objective(),
        ))
    }

    /// The balanced network an AC OTS solution states, ready for `emit`.
    fn _ac_ots_solved_network(&self) -> PyResult<Self> {
        let module = powerio::transform::materialize_ac_ots_solution(
            self.module()?,
            self.ac_ots_solution()?,
        )
        .map_err(|error| core_error_pyerr(&error))?
        .map_value(powerio::PioValue::from);
        Ok(Self {
            module: Some(module),
        })
    }

    fn _to_mc_ac_pf_instance(&self) -> PyResult<Self> {
        let module = powerio::transform::to_mc_ac_pf_instance(self.module()?)
            .map_err(|error| core_error_pyerr(&error))?
            .map_value(powerio::PioValue::McAcPfInstance);
        Ok(Self {
            module: Some(module),
        })
    }

    fn _to_mc_ac_opf_instance(&self) -> PyResult<Self> {
        let module = powerio::transform::to_mc_ac_opf_instance(self.module()?)
            .map_err(|error| core_error_pyerr(&error))?
            .map_value(powerio::PioValue::McAcOpfInstance);
        Ok(Self {
            module: Some(module),
        })
    }

    fn _to_lindist3flow_opf_instance(&self) -> PyResult<Self> {
        let module = powerio::transform::to_lindist3flow_opf_instance(self.module()?)
            .map_err(|error| core_error_pyerr(&error))?
            .map_value(powerio::PioValue::LinDist3FlowOpfInstance);
        Ok(Self {
            module: Some(module),
        })
    }

    fn _to_lindist3flow_pf_instance(&self) -> PyResult<Self> {
        let module = powerio::transform::to_lindist3flow_pf_instance(self.module()?)
            .map_err(|error| core_error_pyerr(&error))?
            .map_value(powerio::PioValue::LinDist3FlowPfInstance);
        Ok(Self {
            module: Some(module),
        })
    }

    /// The balanced network shared by a balanced calculation instance or
    /// solution. `BalancedNetwork::clone` only retains its copy on write
    /// tables; it does not copy them.
    fn _balanced_calculation_network(&self) -> PyResult<PyBalancedNetwork> {
        let module = self.module()?;
        let network = self.balanced_calculation_network()?.clone();
        Ok(case_from_module(module_with_records(module, network)?))
    }

    /// The balanced network a balanced operating point states, with the
    /// point's values applied to a copy.
    fn _operating_point_network(&self) -> PyResult<PyBalancedNetwork> {
        let module = self.module()?;
        match module.value() {
            powerio::PioValue::BalancedOperatingPoint(point) => {
                let network = powerio::network_with_operating_point(point);
                Ok(case_from_module(module_with_records(module, network)?))
            }
            other => Err(PyTypeError::new_err(format!(
                "OperatingPoint.network requires powerio.OperatingPoint<powerio.BalancedNetwork>; this value is {}",
                other.type_name()
            ))),
        }
    }

    /// The multiconductor network shared by a multiconductor calculation
    /// instance or solution.
    fn _multiconductor_calculation_network(&self) -> PyResult<PyMulticonductorNetwork> {
        let module = self.module()?;
        let network = self.multiconductor_calculation_network()?.clone();
        Ok(PyMulticonductorNetwork::from_module(module_with_records(
            module, network,
        )?))
    }

    fn _lindist3flow_solution_values(&self, quantity: &str) -> PyResult<Vec<f64>> {
        let values = match self.module()?.value() {
            powerio::PioValue::LinDist3FlowPfSolution(solution) => solution.values(),
            powerio::PioValue::LinDist3FlowOpfSolution(solution) => solution.values(),
            _ => return Err(PyTypeError::new_err("expected a LinDist3Flow solution")),
        };
        Ok(match quantity {
            "terminal_voltage_magnitude_squared" => {
                values.terminal_voltage_magnitude_squared.clone()
            }
            "line_active_power" => values.line_active_power.clone(),
            "line_reactive_power" => values.line_reactive_power.clone(),
            "generator_active_power" => values.generator_active_power.clone(),
            "generator_reactive_power" => values.generator_reactive_power.clone(),
            "source_active_power" => values.source_active_power.clone(),
            "source_reactive_power" => values.source_reactive_power.clone(),
            _ => return Err(pyo3::exceptions::PyKeyError::new_err(quantity.to_owned())),
        })
    }

    fn _lindist3flow_solution_objective(&self) -> PyResult<f64> {
        let powerio::PioValue::LinDist3FlowOpfSolution(solution) = self.module()?.value() else {
            return Err(PyTypeError::new_err("expected a LinDist3Flow OPF solution"));
        };
        Ok(solution.objective())
    }

    fn _lindist3flow_solution_termination(&self) -> PyResult<&'static str> {
        let termination = match self.module()?.value() {
            powerio::PioValue::LinDist3FlowPfSolution(solution) => solution.termination(),
            powerio::PioValue::LinDist3FlowOpfSolution(solution) => solution.termination(),
            _ => return Err(PyTypeError::new_err("expected a LinDist3Flow solution")),
        };
        Ok(match termination {
            powerio_prob::Termination::Converged => "converged",
            powerio_prob::Termination::IterationLimit => "iteration_limit",
            powerio_prob::Termination::Infeasible => "infeasible",
            powerio_prob::Termination::Unbounded => "unbounded",
            powerio_prob::Termination::Failed => "failed",
            _ => "not_reported",
        })
    }

    fn _lindist3flow_metadata<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let instance = match self.module()?.value() {
            powerio::PioValue::LinDist3FlowPfInstance(instance) => instance.formulation(),
            powerio::PioValue::LinDist3FlowOpfInstance(instance) => instance,
            powerio::PioValue::LinDist3FlowPfSolution(solution) => {
                solution.instance().formulation()
            }
            powerio::PioValue::LinDist3FlowOpfSolution(solution) => solution.instance(),
            _ => return Err(PyTypeError::new_err("expected a LinDist3Flow calculation")),
        };
        let result = PyDict::new(py);
        result.set_item(
            "nodes",
            instance
                .topology()
                .nodes
                .iter()
                .map(|node| (&node.bus, &node.terminal))
                .collect::<Vec<_>>(),
        )?;
        let conductors = PyList::empty(py);
        for conductor in &instance.topology().conductors {
            let entry = PyDict::new(py);
            entry.set_item("line", &conductor.line)?;
            entry.set_item("source_line_row", conductor.source_line_row)?;
            entry.set_item("conductor_position", conductor.conductor_position)?;
            entry.set_item(
                "parent",
                (&conductor.parent.bus, &conductor.parent.terminal),
            )?;
            entry.set_item("child", (&conductor.child.bus, &conductor.child.terminal))?;
            entry.set_item("reversed", conductor.reversed)?;
            conductors.append(entry)?;
        }
        result.set_item("conductors", conductors)?;
        result.set_item("meshed", instance.topology().meshed)?;
        result.set_item("preparation_policy", instance.preparation().policy.as_str())?;
        let actions = PyList::empty(py);
        for action in &instance.preparation().actions {
            let entry = PyDict::new(py);
            entry.set_item("kind", action.kind.as_str())?;
            entry.set_item("source", &action.source)?;
            entry.set_item("target", action.target.as_deref())?;
            let details = serde_json::to_value(&action.details).map_err(serialize_pyerr)?;
            entry.set_item("details", json_value_to_py(py, &details)?)?;
            actions.append(entry)?;
        }
        result.set_item("preparation_actions", actions)?;
        result.set_item(
            "roots",
            instance
                .topology()
                .roots
                .iter()
                .map(|node| (&node.bus, &node.terminal))
                .collect::<Vec<_>>(),
        )?;
        result.set_item(
            "reference_voltages",
            instance
                .reference()
                .voltages
                .iter()
                .map(|voltage| (voltage.magnitude, voltage.angle))
                .collect::<Vec<_>>(),
        )?;
        result.set_item(
            "reference_provenance",
            match instance.reference().provenance {
                powerio_prob::LinDist3FlowReferenceProvenance::InitialPoint => "initial_point",
                _ => "source_propagated",
            },
        )?;
        Ok(result)
    }

    fn _lindist3flow_limit_checks<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let powerio::PioValue::LinDist3FlowPfSolution(solution) = self.module()?.value() else {
            return Err(PyTypeError::new_err(
                "expected a fixed-dispatch LinDist3Flow solution",
            ));
        };
        let result = PyList::empty(py);
        for check in solution.limit_checks() {
            let entry = PyDict::new(py);
            entry.set_item("line", &check.line)?;
            entry.set_item("conductor", check.conductor)?;
            entry.set_item(
                "kind",
                match check.kind {
                    powerio_prob::LinDist3FlowLimitKind::LineApparentPower => "line_apparent_power",
                    powerio_prob::LinDist3FlowLimitKind::LineCurrentFrom => "line_current_from",
                    powerio_prob::LinDist3FlowLimitKind::LineCurrentTo => "line_current_to",
                    _ => "unknown",
                },
            )?;
            entry.set_item("unit", check.kind.unit())?;
            entry.set_item("value", check.value)?;
            entry.set_item("limit", check.limit)?;
            entry.set_item("loading_ratio", check.loading_ratio)?;
            entry.set_item("overloaded", check.overloaded)?;
            entry.set_item("constraint_enforced", check.constraint_enforced)?;
            result.append(entry)?;
        }
        Ok(result)
    }

    fn _mc_sequential_settings<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let sim = self.mc_sequential_simulation()?;
        let s = sim.settings();
        let result = PyDict::new(py);
        result.set_item(
            "mode",
            match s.mode {
                powerio::McSimulationMode::Daily => "daily",
                powerio::McSimulationMode::Yearly => "yearly",
                powerio::McSimulationMode::Dutycycle => "dutycycle",
                powerio::McSimulationMode::Time => "time",
                _ => "unknown",
            },
        )?;
        result.set_item(
            "shape_class",
            match s.shape_class {
                powerio::McShapeClass::Daily => "daily",
                powerio::McShapeClass::Yearly => "yearly",
                powerio::McShapeClass::Duty => "duty",
                powerio::McShapeClass::None => "none",
                _ => "unknown",
            },
        )?;
        result.set_item("initial_time_seconds", s.initial_time.as_seconds_f64())?;
        result.set_item("step_seconds", s.step.as_seconds_f64())?;
        result.set_item("step_count", s.step_count)?;
        result.set_item(
            "clock_after_run_seconds",
            sim.clock_after_run().as_seconds_f64(),
        )?;
        result.set_item("year", s.year)?;
        result.set_item("load_multiplier", s.load_multiplier)?;
        result.set_item("default_growth_percent", s.default_growth_percent)?;
        result.set_item("controls_off", s.controls_off)?;
        result.set_item(
            "control_mode_override_recorded",
            s.control_mode_override_recorded,
        )?;
        result.set_item(
            "load_law_policy",
            match s.load_law_policy {
                powerio::LoadLawQualificationPolicy::QualifiedDssSubset => "qualified_dss_subset",
                powerio::LoadLawQualificationPolicy::NativeSolverLaws => "native_solver_laws",
                _ => "unknown",
            },
        )?;
        result.set_item("compatibility_engine", &s.compatibility_engine)?;
        result.set_item("load_profile_count", sim.load_profiles().len())?;
        result.set_item("growth_profile_count", sim.growth_profiles().len())?;
        Ok(result)
    }

    fn _mc_sequential_capability_report<'py>(
        &self,
        py: Python<'py>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let report = self.mc_sequential_simulation()?.capability_report();
        let result = PyDict::new(py);
        result.set_item("qualified", report.is_qualified())?;
        let findings = PyList::empty(py);
        for f in &report.findings {
            let item = PyDict::new(py);
            item.set_item(
                "severity",
                match f.severity {
                    powerio::dist::ReadinessSeverity::Blocker => "blocker",
                    powerio::dist::ReadinessSeverity::Warning => "warning",
                },
            )?;
            item.set_item("code", &f.code)?;
            item.set_item("component", f.component.as_ref().map(ToString::to_string))?;
            item.set_item("message", &f.message)?;
            item.set_item("action", &f.action)?;
            findings.append(item)?;
        }
        result.set_item("findings", findings)?;
        let inactive = PyList::empty(py);
        for rec in &report.inactive_controls {
            let item = PyDict::new(py);
            item.set_item("class", &rec.class)?;
            item.set_item("name", &rec.name)?;
            item.set_item("target_element", &rec.target_element)?;
            inactive.append(item)?;
        }
        result.set_item("inactive_controls", inactive)?;
        let sources = PyList::empty(py);
        for src in &report.source_equivalents {
            let item = PyDict::new(py);
            item.set_item("name", &src.name)?;
            item.set_item("physical_bus", &src.physical_bus)?;
            item.set_item("emf_bus", &src.emf_bus)?;
            item.set_item("impedance_line", &src.impedance_line)?;
            item.set_item("ideal_sources", &src.ideal_sources)?;
            sources.append(item)?;
        }
        result.set_item("source_equivalents", sources)?;
        Ok(result)
    }

    fn _mc_sequential_load_branches<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let sim = self.mc_sequential_simulation()?;
        let out = PyList::empty(py);
        for b in sim.load_branches() {
            let item = PyDict::new(py);
            item.set_item("load", b.id.load())?;
            item.set_item("branch_index", b.id.branch_index())?;
            item.set_item("from_terminal", b.id.from_terminal())?;
            item.set_item("to_terminal", b.id.to_terminal())?;
            item.set_item("bus", &b.bus)?;
            item.set_item("return_is_grounded", b.return_is_grounded)?;
            out.append(item)?;
        }
        Ok(out)
    }

    fn _mc_sequential_step_schedule<'py>(
        &self,
        py: Python<'py>,
        step_index: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let sim = self.mc_sequential_simulation()?;
        let sched = sim
            .step_schedule(step_index)
            .map_err(|error| core_error_pyerr(&error))?;
        let out = PyDict::new(py);
        out.set_item("step_index", sched.step_index)?;
        out.set_item("sample_time_seconds", sched.sample_time.as_seconds_f64())?;
        out.set_item(
            "interval_duration_seconds",
            sched.interval_duration.as_seconds_f64(),
        )?;
        out.set_item("next_clock_seconds", sched.next_clock.as_seconds_f64())?;
        Ok(out)
    }

    fn _mc_sequential_evaluate_loads_at<'py>(
        &self,
        py: Python<'py>,
        seconds: f64,
    ) -> PyResult<Bound<'py, PyList>> {
        let sim = self.mc_sequential_simulation()?;
        let instant = powerio::SimulationInstant::from_seconds_f64(seconds)
            .map_err(|error| core_error_pyerr(&error))?;
        let evaluated = sim
            .evaluate_loads_at(instant)
            .map_err(|error| core_error_pyerr(&error))?;
        let out = PyList::empty(py);
        for entry in evaluated {
            let item = PyDict::new(py);
            item.set_item("load", entry.branch.load())?;
            item.set_item("branch_index", entry.branch.branch_index())?;
            item.set_item("from_terminal", entry.branch.from_terminal())?;
            item.set_item("to_terminal", entry.branch.to_terminal())?;
            item.set_item("p_w", entry.p_w)?;
            item.set_item("q_var", entry.q_var)?;
            out.append(item)?;
        }
        Ok(out)
    }

    /// The exact typed instance solved by a calculation solution.
    fn _calculation_solution_instance(&self) -> PyResult<Self> {
        let value = match &self.module()?.value() {
            powerio::PioValue::DcPfSolution(solution) => {
                powerio::PioValue::DcPfInstance(solution.instance().clone())
            }
            powerio::PioValue::AcPfSolution(solution) => {
                powerio::PioValue::AcPfInstance(solution.instance().clone())
            }
            powerio::PioValue::DcOpfSolution(solution) => {
                powerio::PioValue::DcOpfInstance(solution.instance().clone())
            }
            powerio::PioValue::AcOpfSolution(solution) => {
                powerio::PioValue::AcOpfInstance(solution.instance().clone())
            }
            powerio::PioValue::AcOtsSolution(solution) => {
                powerio::PioValue::AcOtsInstance(solution.instance().clone())
            }
            powerio::PioValue::SocwrOpfSolution(solution) => {
                powerio::PioValue::AcOpfInstance(solution.instance().clone())
            }
            powerio::PioValue::McAcPfSolution(solution) => {
                powerio::PioValue::McAcPfInstance(solution.instance().clone())
            }
            powerio::PioValue::McAcOpfSolution(solution) => {
                powerio::PioValue::McAcOpfInstance(solution.instance().clone())
            }
            powerio::PioValue::LinDist3FlowPfSolution(solution) => {
                powerio::PioValue::LinDist3FlowPfInstance(solution.instance().clone())
            }
            powerio::PioValue::LinDist3FlowOpfSolution(solution) => {
                powerio::PioValue::LinDist3FlowOpfInstance(solution.instance().clone())
            }
            powerio::PioValue::AcScucSolution(solution) => {
                powerio::PioValue::AcScucInstance(solution.instance().clone())
            }
            other => {
                return Err(PyTypeError::new_err(format!(
                    "{} is not a calculation solution",
                    other.type_name()
                )));
            }
        };
        self.child(value)
    }

    /// The source neutral scheduling, reserve, and contingency inputs of an
    /// AC security constrained unit commitment instance.
    fn _ac_scuc_inputs(&self) -> PyResult<PyScucInputs> {
        Ok(PyScucInputs {
            inner: self.ac_scuc_instance()?.inputs().clone(),
        })
    }

    /// How an AC security constrained unit commitment calculation ended.
    fn _ac_scuc_solution_termination(&self) -> PyResult<&'static str> {
        match self.ac_scuc_solution()?.termination() {
            powerio_prob::Termination::Converged => Ok("converged"),
            powerio_prob::Termination::IterationLimit => Ok("iteration_limit"),
            powerio_prob::Termination::Infeasible => Ok("infeasible"),
            powerio_prob::Termination::Unbounded => Ok("unbounded"),
            powerio_prob::Termination::Failed => Ok("failed"),
            powerio_prob::Termination::NotReported => Ok("not_reported"),
            _ => Err(PyValueError::new_err(
                "this powerio build returned an unsupported termination value",
            )),
        }
    }

    /// Numerical residuals reported with an AC SCUC solution.
    fn _ac_scuc_solution_residuals(&self) -> PyResult<PyResiduals> {
        Ok(PyResiduals {
            inner: *self.ac_scuc_solution()?.residuals(),
        })
    }

    /// Producer or solver identity recorded with an AC SCUC solution.
    fn _ac_scuc_solution_producer(&self) -> PyResult<Option<String>> {
        Ok(self.ac_scuc_solution()?.producer().map(str::to_owned))
    }

    /// Per interval network outputs from an AC SCUC solution.
    fn _ac_scuc_solution_network_outputs(&self) -> PyResult<PyScucNetworkOutputs> {
        Ok(PyScucNetworkOutputs {
            inner: self.ac_scuc_solution()?.network_outputs().clone(),
        })
    }

    /// Per interval dispatchable device outputs from an AC SCUC solution.
    fn _ac_scuc_solution_device_outputs(&self) -> PyResult<PyScucDeviceOutputs> {
        Ok(PyScucDeviceOutputs {
            inner: self.ac_scuc_solution()?.device_outputs().clone(),
        })
    }

    /// Objective value reported with an AC SCUC solution.
    fn _ac_scuc_solution_objective(&self) -> PyResult<Option<f64>> {
        Ok(self.ac_scuc_solution()?.objective())
    }

    /// Canonical structural type name; the wrapper exposes it as
    /// `PioModule.type_name`.
    #[getter]
    fn _type_name(&self) -> PyResult<String> {
        Ok(self.module()?.value().type_name().to_owned())
    }

    /// The module's diagnostics, in encounter order.
    #[getter]
    fn diagnostics(&self) -> PyResult<Vec<PyDiagnostic>> {
        Ok(self
            .module()?
            .diagnostics()
            .iter()
            .map(PyDiagnostic::from)
            .collect())
    }

    /// Validate and apply one homogeneous batch of typed updates atomically.
    fn _apply_updates(&mut self, updates: &Bound<'_, PyAny>) -> PyResult<PyUpdateReport> {
        let batch = extract_update_batch(updates)?;
        if matches!(batch, PyUpdateBatch::Empty) {
            return Ok(PyUpdateReport {
                inner: powerio_prob::UpdateReport::default(),
            });
        }
        let source = self.module()?;
        let (updated, report) = apply_update_batch(source, &batch)?;
        self.module = Some(updated);
        Ok(PyUpdateReport { inner: report })
    }

    /// Replace one bus's aggregate active demand through a named allocation
    /// rule owned by PowerIO.
    #[pyo3(signature = (bus_id, total, *, allocation="proportional_to_current_active_power"))]
    fn _apply_bus_load_active_power(
        &mut self,
        bus_id: usize,
        total: &PyActivePower,
        allocation: &str,
    ) -> PyResult<PyUpdateReport> {
        let (updated, report) =
            apply_bus_load_active_power_to_module(self.module()?, bus_id, total.inner, allocation)?;
        self.module = Some(updated);
        Ok(PyUpdateReport { inner: report })
    }

    /// Apply updates to one collection entry while retaining the collection.
    #[pyo3(signature = (updates, *, time_index=None, scenario_id=None))]
    fn _apply_collection_updates(
        &mut self,
        updates: &Bound<'_, PyAny>,
        time_index: Option<usize>,
        scenario_id: Option<&str>,
    ) -> PyResult<PyUpdateReport> {
        if time_index.is_none() && scenario_id.is_none() {
            return Err(PyTypeError::new_err(
                "a collection entry update requires a time index or scenario ID",
            ));
        }
        let batch = extract_update_batch(updates)?;
        if matches!(batch, PyUpdateBatch::Empty) {
            return Ok(PyUpdateReport {
                inner: powerio_prob::UpdateReport::default(),
            });
        }
        let (updated, report) =
            apply_collection_entry_updates(self.module()?, time_index, scenario_id, &batch)?;
        self.module = Some(updated);
        Ok(PyUpdateReport { inner: report })
    }

    fn _time_series_len(&self) -> PyResult<usize> {
        let powerio::PioValue::TimeSeries(series) = &self.module()?.value() else {
            return Err(PowerIODataError::new_err(
                "the module value is not a TimeSeries",
            ));
        };
        Ok(series.len())
    }

    fn _time_series_points(&self) -> PyResult<Vec<(String, Option<f64>)>> {
        let powerio::PioValue::TimeSeries(series) = &self.module()?.value() else {
            return Err(PowerIODataError::new_err(
                "the module value is not a TimeSeries",
            ));
        };
        Ok(series
            .time_points()
            .iter()
            .map(|point| {
                (
                    point.label().to_owned(),
                    point.duration().map(|duration| duration.as_secs_f64()),
                )
            })
            .collect())
    }

    fn _time_series_get(&self, index: usize) -> PyResult<Self> {
        let powerio::PioValue::TimeSeries(series) = &self.module()?.value() else {
            return Err(PowerIODataError::new_err(
                "the module value is not a TimeSeries",
            ));
        };
        let value = series
            .get(index)
            .ok_or_else(|| PyValueError::new_err("time series index out of range"))?;
        self.child(value.clone())
    }

    fn _scenario_entries(&self) -> PyResult<Vec<(String, Option<f64>)>> {
        let powerio::PioValue::ScenarioSet(scenarios) = &self.module()?.value() else {
            return Err(PowerIODataError::new_err(
                "the module value is not a ScenarioSet",
            ));
        };
        Ok(scenarios
            .iter()
            .map(|scenario| (scenario.id().as_str().to_owned(), scenario.probability()))
            .collect())
    }

    fn _scenario_get(&self, id: &str) -> PyResult<Self> {
        let powerio::PioValue::ScenarioSet(scenarios) = &self.module()?.value() else {
            return Err(PowerIODataError::new_err(
                "the module value is not a ScenarioSet",
            ));
        };
        let value = scenarios
            .get(id)
            .ok_or_else(|| PyValueError::new_err(format!("unknown scenario ID {id:?}")))?;
        self.child(value.clone())
    }

    /// Readiness of the multiconductor value for the balanced lowering, as
    /// JSON: the inspect half of the transformation.
    #[pyo3(signature = (base_mva=100.0))]
    fn lowering_readiness_json(&self, base_mva: f64) -> PyResult<String> {
        let readiness = powerio::transform::to_balanced_report(
            self.module()?,
            powerio::transform::MulticonductorToBalancedOptions {
                base_mva,
                ..Default::default()
            },
        )
        .map_err(|error| core_error_pyerr(&error))?;
        let diagnostics = diagnostics_json_array(&readiness.diagnostics);
        let payload = serde_json::json!({
            "convention": readiness.convention,
            "base_mva": readiness.base_mva,
            "ready": readiness.is_ready(),
            "assumptions": readiness.assumptions,
            "approximations": readiness.approximations,
            "diagnostics": diagnostics,
        });
        serde_json::to_string(&payload).map_err(serialize_pyerr)
    }

    /// Lower the multiconductor value to a balanced module. Common records
    /// carry over, retained source is severed after the kind-changing pass,
    /// and the pass appends its findings and one Transform history entry. On
    /// refusal the handle keeps its module and
    /// the raised `PowerIODataError` carries the refusal's diagnostic code as
    /// `.code` and its structured findings as `.diagnostics` (a list of
    /// dicts with `code`/`severity`/`message`/`target`).
    #[pyo3(signature = (base_mva=100.0))]
    fn lower_to_balanced(&self, base_mva: f64) -> PyResult<Self> {
        let source = self.module()?;
        let powerio::PioValue::MulticonductorNetwork(network) = &source.value() else {
            let Err(error) = powerio::transform::to_balanced_report(
                source,
                powerio::transform::MulticonductorToBalancedOptions {
                    base_mva,
                    ..Default::default()
                },
            ) else {
                unreachable!("a non-multiconductor value cannot pass the type check")
            };
            return Err(core_error_pyerr(&error));
        };
        // The transform owns its input. Give it a record-complete sibling so
        // both success and refusal leave the caller's module usable.
        let module = module_with_records(
            source,
            powerio::PioValue::MulticonductorNetwork(network.clone()),
        )?;
        match powerio::transform::to_balanced(
            module,
            powerio::transform::MulticonductorToBalancedOptions {
                base_mva,
                ..Default::default()
            },
        ) {
            Ok(lowered) => Ok(Self {
                module: Some(lowered),
            }),
            Err((_module, error)) => {
                let err = PowerIODataError::new_err(error.to_string());
                let code = error.diagnostics.first().map(|d| d.code().to_owned());
                let diagnostics: Vec<serde_json::Value> = error
                    .diagnostics
                    .iter()
                    .map(|d| {
                        serde_json::json!({
                            "code": d.code(),
                            "severity": d.severity().as_str(),
                            "message": d.message(),
                            "target": d.target(),
                        })
                    })
                    .collect();
                Python::attach(|py| -> PyResult<()> {
                    if let Some(code) = &code {
                        err.value(py).setattr("code", code)?;
                    }
                    let list = json_value_to_py(py, &serde_json::Value::Array(diagnostics))?;
                    err.value(py).setattr("diagnostics", list)?;
                    Ok(())
                })?;
                Err(err)
            }
        }
    }

    /// The balanced network value as a network handle (cheap table share).
    fn as_balanced_network(&self) -> PyResult<PyBalancedNetwork> {
        let module = self.module()?;
        let powerio::PioValue::BalancedNetwork(network) = &module.value() else {
            return Err(PowerIODataError::new_err(format!(
                "the module carries a {} value; as_balanced_network takes a balanced network",
                module.value().type_name()
            )));
        };
        Ok(case_from_module(module_with_records(
            module,
            network.clone(),
        )?))
    }

    /// The multiconductor network value as a network handle.
    fn as_multiconductor_network(&self) -> PyResult<PyMulticonductorNetwork> {
        let module = self.module()?;
        let powerio::PioValue::MulticonductorNetwork(network) = &module.value() else {
            return Err(PowerIODataError::new_err(format!(
                "the module carries a {} value; as_multiconductor_network takes a \
                 multiconductor network",
                module.value().type_name()
            )));
        };
        Ok(PyMulticonductorNetwork::from_module(module_with_records(
            module,
            network.clone(),
        )?))
    }

    fn __repr__(&self) -> String {
        match &self.module {
            Some(module) => format!(
                "PioModule(value={}, diagnostics={}, history={})",
                module.value().type_name(),
                module.diagnostics().len(),
                module.history().len()
            ),
            None => "PioModule(<consumed>)".to_owned(),
        }
    }
}

/// Classify top level JSON markers. Returns `(status, domain, format)`.
///
/// `status` is `known` for a case document, or the classification family
/// itself for the outcomes that are not one: `module` (PowerIO IR),
/// `ambiguous`, or `unknown`. `domain` is `transmission` or `distribution`,
/// and both it and `format` are set only when `status` is `known`.
/// `json_classes()` returns the closed set of families.
#[pyfunction]
fn classify_json_text(text: &str) -> (String, Option<String>, Option<String>) {
    let class = classify_balanced_json_text(text);
    match class {
        JsonClass::Case(Detection::Known(format)) => (
            "known".into(),
            Some(class.family().into()),
            Some(format.name().into()),
        ),
        _ => (class.family().into(), None, None),
    }
}

/// The closed set of JSON classification families, in the spelling every
/// PowerIO surface uses.
#[pyfunction]
fn json_classes() -> Vec<String> {
    powerio_tx::JSON_CLASSES
        .iter()
        .map(|s| (*s).to_owned())
        .collect()
}

/// Resolve a format alias to `(token, extension, is_directory, can_emit)`.
#[pyfunction]
fn resolve_format(name: &str) -> Option<(String, Option<String>, bool, bool)> {
    powerio::resolve_format(name).map(|info| {
        (
            info.token.to_owned(),
            info.extension.map(str::to_owned),
            info.is_directory,
            info.can_emit,
        )
    })
}

/// Tolerant read of a geographic sidecar (headerless buscoords CSV, aliased
/// CSV/JSON records, GeoJSON): returns `{"geojson": <canonical form>,
/// "diagnostics": [...]}`. `name_hint` (a file name) picks CSV against JSON;
/// otherwise the content is sniffed.
#[pyfunction(signature = (text, name_hint = None))]
fn parse_geo<'py>(
    py: Python<'py>,
    text: &str,
    name_hint: Option<&str>,
) -> PyResult<Bound<'py, PyDict>> {
    let parsed = powerio::GeoLayer::parse(text, name_hint).map_err(core_pyerr)?;
    let out = PyDict::new(py);
    out.set_item("geojson", parsed.layer.to_geojson())?;
    let diagnostics: Vec<PyDiagnostic> =
        parsed.diagnostics.iter().map(PyDiagnostic::from).collect();
    out.set_item("diagnostics", diagnostics)?;
    Ok(out)
}

/// A `{matched_buses, matched_branches, unmatched_features, unlocated_buses,
/// unlocated_branches, notes}` dict from one geo apply pass.
fn geo_report_dict<'py>(
    py: Python<'py>,
    report: &powerio::GeoApplyReport,
) -> PyResult<Bound<'py, PyDict>> {
    let out = PyDict::new(py);
    out.set_item("matched_buses", report.matched_buses)?;
    out.set_item("matched_branches", report.matched_branches)?;
    out.set_item("unmatched_features", report.unmatched_features)?;
    out.set_item("unlocated_buses", report.unlocated_buses)?;
    out.set_item("unlocated_branches", report.unlocated_branches)?;
    out.set_item("notes", report.notes.clone())?;
    Ok(out)
}

/// The `{cases, resolved, unresolved, unrecognized_statements, case_results,
/// diagnostics}` dict from one contingency resolution.
///
/// Each bound component states `type`, the table its `row` indexes, and `id`,
/// the element's own identity, which is `None` when the network states none
/// for the row.
fn contingency_resolution_dict<'py>(
    py: Python<'py>,
    resolution: &powerio::ContingencyResolution,
    diagnostics: &[powerio_core::Diagnostic],
) -> PyResult<Bound<'py, PyDict>> {
    let case_results = PyList::empty(py);
    for case in &resolution.cases {
        let components = PyList::empty(py);
        for component in &case.components {
            let item = PyDict::new(py);
            item.set_item("type", component.component_type)?;
            item.set_item("id", component.id.as_ref().map(|id| id.local_id()))?;
            item.set_item("row", component.row)?;
            item.set_item("in_service", component.in_service)?;
            components.append(item)?;
        }
        let unresolved = PyList::empty(py);
        for action in &case.unresolved {
            let item = PyDict::new(py);
            item.set_item("action", action.action.to_con_statement())?;
            item.set_item("reason", action.reason.name())?;
            unresolved.append(item)?;
        }
        let entry = PyDict::new(py);
        entry.set_item("name", &case.name)?;
        entry.set_item("resolved", case.is_resolved())?;
        entry.set_item("components", components)?;
        entry.set_item("unresolved", unresolved)?;
        case_results.append(entry)?;
    }

    let out = PyDict::new(py);
    out.set_item("cases", resolution.cases.len())?;
    out.set_item("resolved", resolution.resolved)?;
    out.set_item("unresolved", resolution.unresolved)?;
    out.set_item(
        "unrecognized_statements",
        resolution.unrecognized_statements,
    )?;
    out.set_item("case_results", case_results)?;
    let diagnostics: Vec<PyDiagnostic> = diagnostics.iter().map(PyDiagnostic::from).collect();
    out.set_item("diagnostics", diagnostics)?;
    Ok(out)
}

#[pymodule]
fn _powerio(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add("PowerIOError", m.py().get_type::<PowerIOError>())?;
    m.add("PowerIOParseError", m.py().get_type::<PowerIOParseError>())?;
    m.add("PowerIODataError", m.py().get_type::<PowerIODataError>())?;
    m.add(
        "PanicException",
        m.py().get_type::<pyo3::panic::PanicException>(),
    )?;
    m.add("PANIC_CODE", codes::BIND_PY_PANIC.code)?;
    m.add("SIMAUTO_CODE", codes::BIND_PY_SIMAUTO.code)?;
    m.add_class::<PyBalancedNetwork>()?;
    m.add_class::<cim::PyCimProfiles>()?;
    m.add_class::<PyBusMerge>()?;
    m.add_class::<PyMulticonductorNetwork>()?;
    m.add_class::<PyPioModule>()?;
    m.add_class::<collection::PyCollection>()?;
    m.add_class::<PyComponentId>()?;
    m.add_class::<PyScucStartupCostAdjustment>()?;
    m.add_class::<PyScucStartupLimit>()?;
    m.add_class::<PyScucEnergyRequirement>()?;
    m.add_class::<PyScucInitialCommitment>()?;
    m.add_class::<PyScucRampLimits>()?;
    m.add_class::<PyScucReserveLimits>()?;
    m.add_class::<PyScucReactiveCapability>()?;
    m.add_class::<PyScucEnergyCostBlock>()?;
    m.add_class::<PyScucReserveCosts>()?;
    m.add_class::<PyScucDevicePeriod>()?;
    m.add_class::<PyScucDevice>()?;
    m.add_class::<PyScucShunt>()?;
    m.add_class::<PyScucBranchSwitchingCost>()?;
    m.add_class::<PyScucTransformerControl>()?;
    m.add_class::<PyScucActiveReserveZone>()?;
    m.add_class::<PyScucReactiveReserveZone>()?;
    m.add_class::<PyScucContingency>()?;
    m.add_class::<PyScucViolationCosts>()?;
    m.add_class::<PyScucInputs>()?;
    m.add_class::<PyResiduals>()?;
    m.add_class::<PyScucNetworkOutputs>()?;
    m.add_class::<PyScucDeviceOutputs>()?;
    m.add_class::<PyActivePower>()?;
    m.add_class::<PyReactivePower>()?;
    m.add_class::<PyApparentPower>()?;
    m.add_class::<PyOperatingPointUpdate>()?;
    m.add_class::<PyNetworkUpdate>()?;
    m.add_class::<PyCalculationUpdate>()?;
    m.add_class::<PyUpdateChange>()?;
    m.add_class::<PyUpdateReport>()?;
    m.add_class::<PyDiagnostic>()?;
    m.add_class::<PySourceSpan>()?;
    m.add_function(wrap_pyfunction!(versions_json, m)?)?;
    m.add_function(wrap_pyfunction!(classify_json_text, m)?)?;
    m.add_function(wrap_pyfunction!(json_classes, m)?)?;
    m.add_function(wrap_pyfunction!(resolve_format, m)?)?;
    m.add_function(wrap_pyfunction!(parse_geo, m)?)?;
    // Whether the gridfm Parquet surface (arrow/parquet) was compiled in, so the
    // pure-Python layer can raise an ImportError instead of an AttributeError.
    m.add("_has_gridfm", cfg!(feature = "gridfm"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::module_with_records;

    fn balanced_handle(bytes: &[u8], name: &str, format: &str) -> super::PyBalancedNetwork {
        super::PyPioModule::_parse_memory(bytes, name, Some(format), None, None, None, None)
            .unwrap()
            .as_balanced_network()
            .unwrap()
    }

    #[test]
    fn balanced_metadata_defers_the_analysis_index() {
        let network = balanced_handle(
            include_bytes!("../../tests/data/case14.m"),
            "case.m",
            "matpower",
        );
        assert!(network.core.get().is_none());
        assert_eq!(network.n_buses(), 14);
        assert_eq!(network.n_branches(), 20);
        assert_eq!(network.n_lines().unwrap(), 17);
        assert_eq!(network.n_generators(), 5);
        assert_eq!(network.n_loads(), 11);
        assert_eq!(network.n_substations(), 0);
        assert!(network.core.get().is_none());

        // The source module has already been dropped; the owned handle keeps
        // its tables alive and builds its analysis data only when requested.
        assert_eq!(network.n_islands(), 1);
        assert!(network.core.get().is_some());
        assert!(std::ptr::eq(network.core(), network.core()));
    }

    #[test]
    fn lazy_balanced_index_matches_fresh_matrix_and_topology_views() {
        use super::{
            BuildOptions, IndexedNetwork, Scheme, calc_admittance_matrix, calc_bprime_matrix,
        };
        // The original case has a zero-impedance second star leg. This
        // comparison needs all three windings to have a finite admittance.
        let finite_three_winding = include_str!("../../tests/data/psse/case3_3w_v33.raw")
            .replace("3.00000E-1, 100.00", "2.50000E-1, 100.00");
        for (bytes, name, format) in [
            (
                include_bytes!("../../tests/data/case14.m").as_slice(),
                "case.m",
                "matpower",
            ),
            (finite_three_winding.as_bytes(), "case.raw", "psse"),
        ] {
            let network = balanced_handle(bytes, name, format);
            assert!(network.core.get().is_none());
            let fresh = IndexedNetwork::new(network.inner());
            for scheme in [Scheme::Bx, Scheme::Xb] {
                let options = BuildOptions {
                    scheme,
                    ..BuildOptions::default()
                };
                let lazy = IndexedNetwork::with_core(network.inner(), network.core());
                assert_eq!(
                    calc_bprime_matrix(&lazy, &options).unwrap(),
                    calc_bprime_matrix(&fresh, &options).unwrap()
                );
                let actual = calc_admittance_matrix(&lazy, &options).unwrap();
                let expected = calc_admittance_matrix(&fresh, &options).unwrap();
                assert_eq!(actual.g, expected.g);
                assert_eq!(actual.b, expected.b);
                assert_eq!(network.n_islands(), fresh.calc_island_count());
                assert_eq!(
                    network.reference_bus_indices(),
                    fresh.reference_bus_indices()
                );
            }
            assert!(std::ptr::eq(network.core(), network.core()));
        }
    }

    #[test]
    fn replaced_and_derived_networks_do_not_reuse_an_old_index() {
        let network = balanced_handle(
            include_bytes!("../../tests/data/case14.m"),
            "case.m",
            "matpower",
        );
        assert_eq!(network.n_islands(), 1);
        let mut changed = network.inner().clone();
        for branch in changed.branches_mut() {
            branch.in_service = false;
        }
        let changed = super::case_from_parts(changed, Vec::new());
        assert!(changed.core.get().is_none());
        assert_eq!(
            changed.n_lines().unwrap(),
            17,
            "counts include out-of-service rows"
        );
        assert_eq!(changed.n_islands(), 14);
        assert_eq!(network.n_islands(), 1);

        let normalized = network.to_normalized().unwrap();
        assert!(normalized.core.get().is_none());
        assert!(normalized.n_lines().is_err());
        assert!(
            normalized.core.get().is_none(),
            "a refused count does not build analysis data"
        );
        assert_eq!(normalized.n_islands(), 1);

        let merge = network
            .merge_buses(true, Some("exact"), None, "fold")
            .unwrap();
        assert!(merge.network().core.get().is_none());
        assert_eq!(merge.network.n_islands(), 1);
        let cloned = merge.network();
        assert!(cloned.core.get().is_some());
        assert_eq!(cloned.n_islands(), 1);
    }

    #[test]
    fn sincal_multiconductor_reaches_the_existing_python_module_type() {
        let mut connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch(include_str!(
                "../../tests/data/sincal/synthetic-multiconductor.sql"
            ))
            .unwrap();
        let native = connection.serialize("main").unwrap().to_vec();
        let parsed = super::PyPioModule::_parse_memory(
            &native,
            "case.db",
            Some("sincal-multiconductor"),
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let module = parsed.module().unwrap();
        let powerio::PioValue::MulticonductorNetwork(network) = module.value() else {
            panic!("wrong SINCAL family")
        };
        assert_eq!(network.loads()[0].p_nom, [2000.0, 4000.0, 6000.0]);
        assert_eq!(
            module.source().unwrap().primary_buffer().unwrap().bytes(),
            native
        );
    }

    #[test]
    fn sincal_balanced_reaches_the_existing_python_module_type() {
        const NATIVE: &[u8] = include_bytes!("../../tests/data/sincal/1-LV-rural1--0-sw.sinx");
        let parsed = super::PyPioModule::_parse_memory(
            NATIVE,
            "case.sinx",
            Some("sincal-balanced"),
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let module = parsed.module().unwrap();
        let powerio::PioValue::BalancedNetwork(network) = module.value() else {
            panic!("SINCAL balanced profile changed value family");
        };
        assert_eq!(network.buses().len(), 15);
        assert_eq!(network.loads().len(), 13);
        assert_eq!(
            module.source().unwrap().primary_buffer().unwrap().bytes(),
            NATIVE
        );
    }

    #[test]
    fn typed_module_copy_keeps_every_common_record_and_retained_source() {
        use powerio_core::{
            Diagnostic, DiagnosticCode, DiagnosticSeverity, HistoryEntry, HistoryId, HistoryKind,
            PioModule, Producer, Source, SourceDescriptor, SourceId, SourceMapEntry,
            SourceRelation, SourceSpan,
        };

        let network = powerio::BalancedNetwork::new("copy-test", 100.0);
        let retained = Source::from_memory("case.m", b"test".to_vec()).unwrap();
        let source_id = SourceId::new("input").unwrap();
        let span = SourceSpan::new(source_id.clone(), 0, 4).unwrap();
        let mut source = PioModule::new(powerio::PioValue::BalancedNetwork(network.clone()))
            .with_producer(Producer::new("binding-test", "1").unwrap())
            .with_source(retained);
        source
            .add_source_descriptor(SourceDescriptor::new(source_id, "case.m", 4).unwrap())
            .unwrap();
        source
            .add_source_map_entry(
                SourceMapEntry::new("/buses", SourceRelation::Exact, vec![span.clone()]).unwrap(),
            )
            .unwrap();
        source
            .add_diagnostic(
                Diagnostic::new(
                    DiagnosticCode::new("PARTNER.TEST.COPY").unwrap(),
                    DiagnosticSeverity::Note,
                    "keep me",
                )
                .with_span(span)
                .unwrap(),
            )
            .unwrap();
        source
            .add_history_entry(
                HistoryEntry::new(HistoryId::new("h1").unwrap(), HistoryKind::Parse, "parse")
                    .unwrap(),
            )
            .unwrap();
        source
            .insert_extension("org.example.test", serde_json::json!({"kept": true}))
            .unwrap();

        let copied = module_with_records(&source, network).unwrap();
        assert_eq!(copied.producer(), source.producer());
        assert_eq!(copied.sources(), source.sources());
        assert_eq!(copied.source_map(), source.source_map());
        assert_eq!(copied.diagnostics().len(), source.diagnostics().len());
        assert_eq!(
            copied.diagnostics()[0].code(),
            source.diagnostics()[0].code()
        );
        assert_eq!(copied.history(), source.history());
        assert_eq!(copied.extensions(), source.extensions());
        assert_eq!(
            copied.source().unwrap().primary_buffer().unwrap().bytes(),
            b"test"
        );
    }
}

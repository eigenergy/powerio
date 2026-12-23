//! Multiconductor distribution network models and converters for OpenDSS
//! `.dss`, PowerModelsDistribution ENGINEERING
//! JSON ("PMD JSON"), the draft JSON schema of the IEEE PES Task Force on
//! Benchmarking Multiconductor OPF ("BMOPF JSON",
//! <https://github.com/distribution-system-opt/dsopt-schema>), and
//! distribution CIM (CIM100 RDF/XML, see [`cim`]).
//!
//! The model uses wire coordinates: string bus IDs, ordered terminal names,
//! explicit grounding, terminal maps on every element, SI units, and radians.
//! The transmission model in `powerio` is positive sequence and remains a
//! separate type.
//!
//! ```no_run
//! let source = powerio_core::Source::open("feeder.dss")?;
//! let module = powerio_dist::parse(source)?;
//! for line in powerio_dist::diagnostics::render_diagnostics(module.diagnostics()) {
//!     eprintln!("parse: {line}");
//! }
//! let emitted = powerio_dist::emit(
//!     &module,
//!     powerio_dist::DistTargetFormat::PmdJson,
//!     powerio_core::Destination::memory("feeder.pmd.json")?,
//! )?;
//! for line in powerio_dist::diagnostics::render_diagnostics(emitted.diagnostics()) {
//!     eprintln!("emit: {line}");
//! }
//! # Ok::<(), powerio_core::Error>(())
//! ```
//!
//! SINCAL adapters are provided by `powerio_tnd::formats::sincal` and the
//! `powerio` facade. This model crate is independent of SQLite and integration.
//!
//! # Fidelity rules
//!
//! Emitting to the retained source format returns the original bytes. Cross
//! format emission uses the typed model and reports fields the target cannot
//! represent through [`powerio_core::EmitResult::diagnostics`]. The DSS reader expands OpenDSS
//! class defaults into explicit model values and records them in
//! [`MulticonductorNetwork::defaulted`]. BMOPF output includes those values.
//! The per fixture results live in `docs/conversion-matrix.md`.
//!
//! # Float formatting
//!
//! Canonical output formats every number as its shortest round trip
//! representation: Rust's `Display` for `.dss`, serde_json (ryu) for both
//! JSON formats. The readers parse with serde_json's `float_roundtrip`
//! feature, so a parse of canonical output recovers the exact bit pattern
//! and canonical emissions are idempotent. JSON cannot carry `Inf`/`NaN`: the
//! PMD emitter uses `null` (PMD restores the value from the field name
//! suffix), and the BMOPF emitter uses `0` with a warning, since the schema
//! requires numbers. The byte exact echo tier is unaffected; it never
//! reformats.

pub mod bmopf;
pub mod cim;
mod collect;
mod connection;
pub mod convert;
mod current_form;
pub mod dense;
pub mod diagnostics;
pub mod dss;
pub mod error;
pub mod geo;
pub mod glm;
pub mod graph;
pub mod kron;
pub mod lindist3flow;
pub mod load_branch;
mod load_shape;
pub use load_shape::RegularLoadShape;
pub mod model;
pub mod overhead;
pub mod pmd;
mod portable_path;
pub mod profile;
pub mod ravens;
pub mod readiness;
pub mod sequence;
mod shielded_cable;
pub mod sim_readiness;
/// The scalar electrical formulas both network families share, which live
/// in powerio-core ([`electrical::calc_impedance_base`], the power factor
/// relations and the voltage power law term).
pub use powerio_core::electrical;
pub mod terminal_index;
#[cfg(test)]
pub(crate) mod testkit;
mod transform_audit;
pub mod transformer;
pub mod voltage_zones;

pub use bmopf::{BMOPF_SCHEMA_ID, BmopfEmitOptions};
pub use cim::{
    CIM_DIST_HEAD_BYTES, CimReadOptions, looks_like_cim_dist, looks_like_cim_dist_header,
    source_looks_like_cim_dist,
};
pub use connection::{
    ConnectionChannel, calc_capacitor_susceptance, calc_coil_susceptance_matrix,
    calc_connection_channels, calc_element_connection, calc_mapped_neutral_position,
    calc_wye_neutral_position, lindist3flow_carries_connection, orient_delta_ring,
};
pub use convert::{
    DistTargetFormat, EmitOptions, classify_distribution_json, emit, emit_with_options, parse,
    parse_dist_target_format, parse_with_cim_options, parse_with_dss_limits,
};
pub use diagnostics::{Diagnostic, DiagnosticCode, DiagnosticSeverity, DiagnosticStage};
pub use dss::{
    DEFAULT_DSS_COMPATIBILITY_ENGINE, DssEmitOptions, DssExtractedSimulation, DssLoadBinding,
    DssLoadReactiveSpec, DssLoadStatus, DssLoadVoltageBounds, DssReadLimits, DssShapeClass,
    DssSimulationImportOptions, DssSimulationMode, extract_dss_simulation,
};
pub use error::{Error, Result};
pub use geo::{
    CoordinateSpace, DistCanvas, DistComponentLocation, DistCoordsKind, DistGeoMeta,
    DistGeographicPoint, DistLocation, DistLocationTarget,
};
pub use graph::{
    DistGraph, DistGraphAttachment, DistGraphAttachmentKind, DistGraphBus, DistGraphEdge,
    DistGraphEdgeKind,
};
pub use kron::{
    NeutralKronAction, NeutralKronBus, NeutralKronGrounding, NeutralKronOptions,
    NeutralKronRecovery, NeutralKronReduction, NeutralKronReport, neutral_kron_reduce,
};
pub use lindist3flow::{
    LinDist3FlowPreparationAction, LinDist3FlowPreparationActionKind,
    LinDist3FlowPreparationPolicy, LinDist3FlowPreparationReport, LinDist3FlowPreparedNetwork,
    prepare_lindist3flow_network,
};
pub use load_branch::{
    LoadBranch, LoadBranchId, resolve_load_branches, resolve_network_load_branches,
};
pub use model::{
    ActivePowerReference, ActivePowerUnit, ConductorMatrix, Configuration, ControlVoltageReference,
    DistBus, DistCapacitor, DistControlProfile, DistGenerator, DistIbr, DistLine, DistLineCode,
    DistLoad, DistLoadVoltageModel, DistShunt, DistSourceFormat, DistSwitch, DistTransformer,
    DistWinding, DistWindingConn, Extras, IbrPrimeMover, IbrTopology, IbrVoltageAggregation,
    MulticonductorNetwork, PowerFactorControl, ReactivePowerReference, ReactivePowerUnit,
    TerminalRole, UntypedObject, VoltVarControl, VoltWattControl, VoltageSource,
    calc_terminal_role, find_unresolved_references,
};
pub use profile::{
    DEFAULT_OPENDSS_DAILY_MULTIPLIERS, DistGrowthProfile, DistLoadProfile, DistProfileCursor,
    DistProfileMeaning, DistProfilePrecision, DistProfileSample, DistProfileSchedule,
    DistSamplingPolicy, calc_default_growth_factor,
};
pub use readiness::{
    ElectricalReadiness, ReadinessFinding, ReadinessSeverity, audit_electrical_readiness,
    require_electrical_readiness,
};
pub use sim_readiness::{
    FixedStateProjection, InactiveControlRecord, LoadLawQualificationPolicy,
    SimulationCapabilityFinding, SimulationCapabilityReport, SourceEquivalentMap,
    audit_simulation_capability, project_fixed_state_network, require_simulation_capability,
};
pub use terminal_index::{MulticonductorTerminalIndex, TerminalIndexError};

mod load_voltage;
pub use load_voltage::{
    ZipLaw, ZipVoltage, calc_load_nominal_admittance, calc_zip_coefficient, calc_zip_nominal_power,
};

//! OpenDSS `.dss` support: tokenizer, RPN, class tables, raw object layer.
//!
//! The semantics mirror the OpenDSS reference implementation
//! (epri-dev/OpenDSS-C): TParser tokenization, executive command dispatch
//! with prefix abbreviation, property resolution in class definition order,
//! and the TRPNCalc expression calculator.

pub mod defaults;
mod emit_project;
mod frequency;
pub(crate) mod geometry;
mod growthshape;
pub mod lex;
mod line;
mod line_history;
mod linecode;
mod load_power;
mod loadshape;
mod primitive;
pub mod prop;
pub mod raw;
pub mod read;
mod rpn;
pub mod sim;
mod solution_mode;
mod source;
mod write;
mod xfmrcode;

pub use lex::{BusSpec, Param, Scanner, Value, VarMap};
pub use raw::{BusCoord, DssReadLimits, RawCommand, RawDss, RawObject, RawProp};
pub use sim::{
    DEFAULT_DSS_COMPATIBILITY_ENGINE, DssExtractedSimulation, DssLoadBinding, DssLoadReactiveSpec,
    DssLoadStatus, DssShapeClass, DssSimulationImportOptions, DssSimulationMode,
    extract_dss_simulation,
};

pub(crate) use emit_project::retained_project;
#[doc(hidden)]
pub use raw::{__parse_raw_file, __parse_raw_with};
pub use read::to_network_from_raw;
pub(crate) use write::emit_validated_dss_text;
pub use write::{DssEmitOptions, DssLoadVoltageBounds};
